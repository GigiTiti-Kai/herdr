use std::time::{Duration, Instant};

use super::{App, SESSION_SAVE_DEBOUNCE};

enum SessionSaveJob {
    Clear,
    Save {
        snapshot: crate::persist::SessionSnapshot,
        history: Option<crate::persist::SessionHistorySnapshot>,
    },
}

impl App {
    pub(super) fn schedule_session_save(&mut self) {
        if self.policy.persist_session {
            self.pane_exit_checkpoint_pending = false;
            self.session_save_deadline = Some(Instant::now() + SESSION_SAVE_DEBOUNCE);
        }
    }

    pub(crate) fn sync_session_save_schedule(&mut self) {
        self.save_handed_out_numbers_now();
        let workspace_ids_changed = std::mem::take(&mut self.state.workspace_ids_changed);
        if self.state.session_dirty {
            self.state.session_dirty = false;
            if workspace_ids_changed {
                // A crash inside the save debounce would bring a closed workspace
                // (and its ids) back on the restart.
                let _ = self.save_session_now();
            } else {
                self.schedule_session_save();
            }
        }
    }

    fn reap_finished_session_save(&mut self) {
        if self
            .session_save_thread
            .as_ref()
            .is_some_and(std::thread::JoinHandle::is_finished)
        {
            if let Some(thread) = self.session_save_thread.take() {
                let _ = thread.join();
            }
        }
    }

    fn capture_session_save_job(&self) -> SessionSaveJob {
        // An empty session still saves once a number was handed out, so a restart
        // does not give a closed workspace's id (and its pane ids) to a new one.
        if self.state.workspaces.is_empty() && crate::workspace::next_workspace_number() <= 1 {
            SessionSaveJob::Clear
        } else {
            let snapshot = crate::persist::capture(
                &self.state.workspaces,
                &self.state.terminals,
                &self.terminal_runtimes,
                self.state.active,
                self.state.selected,
            );
            let history = self.persist_pane_history.then(|| {
                crate::persist::capture_history(
                    &snapshot,
                    &self.state.workspaces,
                    &self.terminal_runtimes,
                )
            });
            SessionSaveJob::Save { snapshot, history }
        }
    }

    pub(crate) fn start_background_session_save(&mut self) {
        if !self.policy.persist_session {
            self.session_save_deadline = None;
            return;
        }

        self.reap_finished_session_save();
        if self.session_save_thread.is_some() {
            self.session_save_deadline = Some(Instant::now() + Duration::from_millis(250));
            return;
        }

        let job = self.capture_session_save_job();
        self.pane_exit_checkpoint_pending = false;
        self.session_save_deadline = None;
        let writer = self.session_writer.clone();
        match std::thread::Builder::new()
            .name("herdr-session-save".into())
            .spawn(move || {
                let _ = run_session_save_job(job, &writer);
            }) {
            Ok(thread) => self.session_save_thread = Some(thread),
            Err(err) => {
                tracing::warn!(err = %err, "failed to spawn session save thread; saving inline");
                let _ = run_session_save_job(self.capture_session_save_job(), &self.session_writer);
            }
        }
    }

    /// Returns false when the session could not be written (already logged), but not
    /// while an unreadable session that could not be backed up holds saves back.
    #[must_use]
    pub(crate) fn save_session_now(&mut self) -> bool {
        self.save_session_now_reserving(0)
    }

    /// Like `save_session_now`, but saves the counter as if `extra` more workspace
    /// numbers were already handed out, so they are on disk before they exist.
    #[must_use]
    pub(crate) fn save_session_now_reserving(&mut self, extra: u64) -> bool {
        if let Some(thread) = self.session_save_thread.take() {
            let _ = thread.join();
        }

        if !self.policy.persist_session {
            self.session_save_deadline = None;
            return true;
        }

        let mut job = self.capture_session_save_job();
        if let SessionSaveJob::Save { snapshot, .. } = &mut job {
            snapshot.next_workspace_number = snapshot.next_workspace_number.saturating_add(extra);
        }
        let saved = run_session_save_job(job, &self.session_writer);
        // This save already holds any removal; saving it again before the reply is waste.
        self.state.workspace_ids_changed = false;
        self.pane_exit_checkpoint_pending = false;
        self.session_save_deadline = None;
        if !saved {
            // Try again after the debounce, so a passing write failure does not lose
            // a removal or a handed-out workspace number until the next change.
            self.state.session_dirty = true;
        }
        saved
    }

    /// Saves only the workspace counter, so a pane-exit checkpoint stays what a restart restores.
    #[must_use]
    pub(super) fn save_workspace_counter_now(&mut self) -> bool {
        if !self.policy.persist_session {
            return true;
        }
        if let Some(thread) = self.session_save_thread.take() {
            let _ = thread.join();
        }
        match self.session_writer.lock() {
            Ok(mut writer) => {
                let result =
                    writer.save_workspace_counter(crate::workspace::next_workspace_number());
                // Same as run_session_save_job: a protected unreadable session does not refuse creates.
                result.is_ok() || writer.unloaded_held_back()
            }
            Err(err) => {
                tracing::warn!(err = %err, "session writer is poisoned; refusing to modify session");
                false
            }
        }
    }

    /// Saves the pane and tab counters of every workspace that handed out a number, so a
    /// crash inside the save debounce does not give a closed pane's or tab's id to a new one.
    /// The net for numbers handed out without a reservation (keyboard, commands).
    pub(crate) fn save_handed_out_numbers_now(&mut self) {
        let counters: Vec<(String, usize, usize)> = self
            .state
            .workspaces
            .iter_mut()
            .filter_map(|ws| {
                std::mem::take(&mut ws.public_numbers_unsaved).then(|| {
                    (
                        ws.id.clone(),
                        ws.next_public_pane_number,
                        ws.next_public_tab_number,
                    )
                })
            })
            .collect();
        if !counters.is_empty() && !self.save_number_counters_or_whole_session_now(&counters) {
            // The full save after the debounce writes the counters too.
            self.state.session_dirty = true;
        }
    }

    /// Puts the next `panes` pane numbers and `tabs` tab numbers of a workspace on disk
    /// before they are handed out. False means they could not be saved, and the caller
    /// must not hand them out.
    #[must_use]
    pub(crate) fn reserve_public_numbers(
        &mut self,
        ws_idx: usize,
        panes: usize,
        tabs: usize,
    ) -> bool {
        let Some(ws) = self.state.workspaces.get(ws_idx) else {
            return true;
        };
        let counters = [(
            ws.id.clone(),
            ws.next_public_pane_number.saturating_add(panes),
            ws.next_public_tab_number.saturating_add(tabs),
        )];
        self.save_number_counters_or_whole_session_now(&counters)
    }

    /// A missing, unreadable or older-format session.json is written whole first.
    fn save_number_counters_or_whole_session_now(
        &mut self,
        counters: &[(String, usize, usize)],
    ) -> bool {
        self.save_number_counters_now(counters)
            || (self.save_session_now() && self.save_number_counters_now(counters))
    }

    fn save_number_counters_now(&mut self, counters: &[(String, usize, usize)]) -> bool {
        if !self.policy.persist_session {
            return true;
        }
        if let Some(thread) = self.session_save_thread.take() {
            let _ = thread.join();
        }
        match self.session_writer.lock() {
            Ok(mut writer) => {
                // Same as run_session_save_job: a protected unreadable session is not a failure.
                writer.save_number_counters(counters).is_ok() || writer.unloaded_held_back()
            }
            Err(err) => {
                tracing::warn!(err = %err, "session writer is poisoned; refusing to modify session");
                false
            }
        }
    }

    pub(crate) fn checkpoint_session_before_pane_exit(&mut self) {
        if !self.policy.persist_session
            || (self.pane_exit_checkpoint_pending && !self.state.session_dirty)
        {
            return;
        }
        let _ = self.save_session_now();
        self.pane_exit_checkpoint_pending = true;
        self.state.session_dirty = false;
    }

    pub(crate) fn finish_checkpointed_pane_exit(&mut self) {
        if self.pane_exit_checkpoint_pending {
            self.state.session_dirty = false;
            // The checkpoint keeps the workspace on purpose; a stale flag would overwrite it.
            self.state.workspace_ids_changed = false;
            self.session_save_deadline = Some(Instant::now() + SESSION_SAVE_DEBOUNCE);
        }
    }

    pub(crate) fn save_session_on_shutdown(&mut self) {
        if self.pane_exit_checkpoint_pending && !self.state.session_dirty {
            self.session_save_deadline = None;
            return;
        }
        let _ = self.save_session_now();
    }
}

fn run_session_save_job(
    job: SessionSaveJob,
    writer: &std::sync::Mutex<crate::persist::SessionWriter>,
) -> bool {
    let mut writer = match writer.lock() {
        Ok(writer) => writer,
        Err(err) => {
            tracing::warn!(err = %err, "session writer is poisoned; refusing to modify session");
            return false;
        }
    };
    let result = match job {
        SessionSaveJob::Clear => writer.clear(),
        SessionSaveJob::Save { snapshot, history } => writer.save(&snapshot, history.as_ref()),
    };
    // Protecting an unreadable session is on purpose and lasts until the user fixes
    // it; counting it as a failure would refuse every new workspace meanwhile.
    result.is_ok() || writer.unloaded_held_back()
}
