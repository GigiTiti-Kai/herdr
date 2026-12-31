use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use crate::api::schema::{
    EventData, EventEnvelope, EventKind, TabTransferParams, TabTransferResult, TransferredPane,
    TransferredTab,
};
use crate::app::App;
use crate::layout::PaneId;

#[derive(Debug)]
pub(crate) struct TransferError {
    pub(crate) code: &'static str,
    pub(crate) message: &'static str,
}

const STALE: TransferError = TransferError {
    code: "tab_transfer_stale",
    message: "The selected tabs or panes changed. Select them again.",
};

#[derive(Debug)]
pub(crate) struct PreparedTransfer {
    pub(crate) workspace_id: String,
    pub(crate) tabs: Vec<PreparedTab>,
    request: TabTransferParams,
    source: usize,
    indices: Vec<usize>,
    cwd: PathBuf,
}

#[derive(Debug, PartialEq, Eq, serde::Serialize)]
pub(crate) struct PreparedTab {
    pub(crate) tab_id: String,
    pub(crate) panes: Vec<PreparedPane>,
}

#[derive(Debug, PartialEq, Eq, serde::Serialize)]
pub(crate) struct PreparedPane {
    pub(crate) pane_id: String,
    pub(crate) terminal_id: String,
    #[serde(skip)]
    internal: PaneId,
}

impl App {
    pub(crate) fn prepare_tab_transfer(
        &self,
        p: &TabTransferParams,
    ) -> Result<PreparedTransfer, TransferError> {
        let source = self
            .state
            .workspaces
            .iter()
            .position(|ws| ws.id == p.workspace_id)
            .ok_or(STALE)?;
        let ws = &self.state.workspaces[source];
        if p.label.trim().is_empty() || p.label.chars().any(char::is_control) {
            return Err(TransferError {
                code: "invalid_request",
                message: "Enter a space name without control characters.",
            });
        }
        if p.tabs.is_empty() || p.tabs.len() >= ws.tabs.len() {
            return Err(TransferError {
                code: "invalid_request",
                message: "Select at least one tab and leave at least one tab in this space.",
            });
        }
        // Compare canonical IDs in display order. General ID parsers also accept positions and aliases.
        let mut requested: HashMap<_, _> = p
            .tabs
            .iter()
            .map(|t| (t.tab_id.as_str(), &t.pane_ids))
            .collect();
        let mut tabs = Vec::with_capacity(p.tabs.len());
        let mut indices = Vec::with_capacity(p.tabs.len());
        for (index, tab) in ws.tabs.iter().enumerate() {
            let tab_id = self.public_tab_id(source, index).ok_or(STALE)?;
            let Some(ids) = requested.remove(tab_id.as_str()) else {
                continue;
            };
            if ids.len() != tab.panes.len() || ids.is_empty() {
                return Err(STALE);
            }
            let mut expected: HashSet<_> = ids.iter().map(String::as_str).collect();
            let mut panes = Vec::with_capacity(ids.len());
            for internal in tab.layout.pane_ids() {
                let pane_id = self.public_pane_id(source, internal).ok_or(STALE)?;
                if !expected.remove(pane_id.as_str()) {
                    return Err(STALE);
                }
                if self.state.plugin_panes.contains_key(&internal) {
                    return Err(TransferError {
                        code: "tab_transfer_protected",
                        message: "Tabs containing plugin panes cannot be moved.",
                    });
                }
                let terminal = self
                    .state
                    .terminals
                    .get(tab.terminal_id(internal).ok_or(STALE)?)
                    .ok_or(STALE)?;
                panes.push(PreparedPane {
                    internal,
                    pane_id,
                    terminal_id: terminal.id.to_string(),
                });
            }
            if panes.len() != ids.len() {
                return Err(STALE);
            }
            indices.push(index);
            tabs.push(PreparedTab { tab_id, panes });
        }
        if tabs.len() != p.tabs.len() {
            return Err(STALE);
        }
        let first = &ws.tabs[indices[0]];
        let cwd = first
            .cwd_for_pane(
                first.root_pane,
                &self.state.terminals,
                &self.terminal_runtimes,
            )
            .ok_or(STALE)?;
        Ok(PreparedTransfer {
            workspace_id: ws.id.clone(),
            tabs,
            request: p.clone(),
            source,
            indices,
            cwd,
        })
    }

    pub(crate) fn commit_tab_transfer(
        &mut self,
        prepared: PreparedTransfer,
    ) -> Result<TabTransferResult, TransferError> {
        // Focus and positions can change while the guard is running. Only move the approved identities.
        let current = self
            .prepare_tab_transfer(&prepared.request)
            .map_err(|_| STALE)?;
        if current.tabs != prepared.tabs {
            return Err(STALE);
        }
        // A protected unreadable session permits ordinary creates without writing the reservation.
        let reserved = self.save_session_now_reserving(1)
            && (!self.policy.persist_session
                || self
                    .session_writer
                    .lock()
                    .is_ok_and(|writer| !writer.unloaded_held_back()));
        if !reserved {
            return Err(TransferError {
                code: "session_save_failed",
                message: "Could not save the session. No tabs were moved.",
            });
        }

        let source = current.source;
        let target = self.state.workspaces.len();
        let ws = &mut self.state.workspaces[source];
        let follow = self.state.active == Some(source) && current.indices.contains(&ws.active_tab);
        let dest = ws.split_off_tabs(&current.indices, current.request.label, current.cwd);
        let workspace_id = dest.id.clone();
        self.state.workspaces.push(dest);
        if follow {
            self.state.active = Some(target);
            if self.state.selected == source {
                self.state.selected = target;
            }
        }
        for pane in current.tabs.iter().flat_map(|t| &t.panes) {
            self.state
                .public_pane_id_aliases
                .insert(pane.pane_id.clone(), pane.internal);
            if let Some(focus) = &mut self.state.previous_pane_focus {
                if focus.pane_id == pane.internal {
                    focus.workspace_id.clone_from(&workspace_id);
                }
            }
            if let Some(target) = self
                .state
                .toast
                .as_mut()
                .and_then(|toast| toast.target.as_mut())
            {
                if target.pane_id == pane.internal {
                    target.workspace_id.clone_from(&workspace_id);
                }
            }
            if let Some(notification) = self
                .state
                .pending_agent_notifications
                .get_mut(&pane.internal)
            {
                notification.workspace_id.clone_from(&workspace_id);
            }
        }
        self.state.mark_session_dirty();
        self.request_git_identity_refresh(std::time::Instant::now());
        // The workspace number is durable already. A failed layout save schedules a retry.
        let _ = self.save_session_now();

        let workspace = self.workspace_info(target);
        self.emit_event(EventEnvelope {
            event: EventKind::WorkspaceCreated,
            data: EventData::WorkspaceCreated {
                workspace: workspace.clone(),
            },
        });
        let mut tabs = Vec::with_capacity(current.tabs.len());
        for (idx, previous) in current.tabs.into_iter().enumerate() {
            let tab = self
                .tab_info(target, idx)
                .expect("transferred tab is present");
            self.emit_event(EventEnvelope {
                event: EventKind::TabClosed,
                data: EventData::TabClosed {
                    tab_id: previous.tab_id.clone(),
                    workspace_id: current.workspace_id.clone(),
                },
            });
            self.emit_event(EventEnvelope {
                event: EventKind::TabCreated,
                data: EventData::TabCreated { tab: tab.clone() },
            });
            let mut panes = Vec::with_capacity(previous.panes.len());
            for old in previous.panes {
                let pane = self
                    .pane_info(target, old.internal)
                    .expect("transferred pane retains its terminal");
                panes.push(TransferredPane {
                    previous_pane_id: old.pane_id.clone(),
                    pane_id: pane.pane_id.clone(),
                    terminal_id: old.terminal_id,
                });
                self.emit_event(EventEnvelope {
                    event: EventKind::PaneMoved,
                    data: EventData::PaneMoved {
                        previous_pane_id: old.pane_id,
                        previous_tab_id: previous.tab_id.clone(),
                        previous_workspace_id: current.workspace_id.clone(),
                        pane: Box::new(pane),
                        created_workspace: Some(workspace.clone()),
                        created_tab: Some(tab.clone()),
                        closed_workspace_id: None,
                        closed_tab_id: Some(previous.tab_id.clone()),
                    },
                });
            }
            tabs.push(TransferredTab {
                previous_tab_id: previous.tab_id,
                tab_id: tab.tab_id,
                panes,
            });
        }
        Ok(TabTransferResult { workspace_id, tabs })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::schema::TabTransferSelection;
    use crate::app::{AppPolicy, AppState};
    use crate::workspace::Workspace;

    fn app() -> App {
        let (_, rx) = tokio::sync::mpsc::unbounded_channel();
        let mut app = App::new(
            &crate::config::Config::default(),
            AppPolicy::TEST,
            None,
            rx,
            crate::api::EventHub::default(),
        );
        app.state = AppState::test_with_adversarial_identity_state();
        for (i, tab) in app.state.workspaces[0].tabs.iter_mut().enumerate() {
            tab.custom_name = Some((i + 1).to_string());
        }
        app
    }

    fn params(app: &App, positions: &[usize]) -> TabTransferParams {
        TabTransferParams {
            workspace_id: app.public_workspace_id(0),
            label: "new space".into(),
            tabs: positions
                .iter()
                .map(|i| TabTransferSelection {
                    tab_id: app.public_tab_id(0, i - 1).unwrap(),
                    pane_ids: app.state.workspaces[0].tabs[i - 1]
                        .layout
                        .pane_ids()
                        .into_iter()
                        .map(|p| app.public_pane_id(0, p).unwrap())
                        .collect(),
                })
                .collect(),
        }
    }

    fn snapshot(app: &App) -> crate::persist::SessionSnapshot {
        crate::persist::capture(
            &app.state.workspaces,
            &app.state.terminals,
            &app.terminal_runtimes,
            app.state.active,
            app.state.selected,
        )
    }

    #[test]
    fn tab_transfer_reverse_selection() {
        let mut app = app();
        app.state.switch_tab(2);
        app.state.switch_tab(0);
        let before = app.state.current_pane_focus_target();
        let next_tab = app.state.workspaces[0].next_public_tab_number;
        let next_pane = app.state.workspaces[0].next_public_pane_number;
        let mut request = params(&app, &[3, 2]);
        request.tabs[0].pane_ids.reverse();
        let prepared = app.prepare_tab_transfer(&request).unwrap();
        assert_eq!(prepared.tabs[0].tab_id, request.tabs[1].tab_id);
        let result = app.commit_tab_transfer(prepared).unwrap();
        let labels = |ws: &Workspace| {
            ws.tabs
                .iter()
                .map(|t| t.custom_name.clone().unwrap())
                .collect::<Vec<_>>()
        };
        let source = &app.state.workspaces[0];
        let dest = &app.state.workspaces[1];
        assert_eq!(labels(source), ["1"]);
        assert_eq!(labels(dest), ["2", "3"]);
        assert_eq!(source.next_public_tab_number, next_tab);
        assert_eq!(source.next_public_pane_number, next_pane);
        assert_eq!(dest.next_public_tab_number, 3);
        assert_eq!(dest.next_public_pane_number, 5);
        assert_eq!(app.state.current_pane_focus_target(), before);
        assert_eq!(
            app.state.previous_pane_focus.as_ref().unwrap().workspace_id,
            dest.id
        );
        assert_eq!(result.workspace_id, dest.id);
        for (idx, tab) in result.tabs.iter().enumerate() {
            assert_eq!(tab.previous_tab_id, request.tabs[1 - idx].tab_id);
            assert!(app.parse_tab_id(&tab.previous_tab_id).is_none());
            assert_eq!(app.parse_tab_id(&tab.tab_id), Some((1, idx)));
            for pane in &tab.panes {
                let (ws, id) = app.parse_current_public_pane_id(&pane.pane_id).unwrap();
                assert_eq!(ws, 1);
                assert_eq!(app.parse_pane_id(&pane.previous_pane_id), Some((1, id)));
                assert_eq!(
                    dest.tabs[idx].terminal_id(id).unwrap().to_string(),
                    pane.terminal_id
                );
            }
        }
        let events: Vec<_> = app
            .event_hub
            .events_after(0)
            .iter()
            .map(|(_, e)| e.event)
            .collect();
        use EventKind::*;
        assert_eq!(
            events,
            [
                WorkspaceCreated,
                TabClosed,
                TabCreated,
                PaneMoved,
                TabClosed,
                TabCreated,
                PaneMoved,
                PaneMoved,
                PaneMoved
            ]
        );
        app.state.assert_invariants_for_test();
    }

    #[tokio::test]
    async fn tab_transfer_split_and_zoom() {
        let mut app = app();
        let tab = &mut app.state.workspaces[0].tabs[2];
        tab.zoomed = true;
        assert!(tab.layout.set_ratio_at(&[], 0.35));
        let pane = tab.layout.focused();
        let terminal = tab.terminal_id(pane).unwrap().clone();
        let (runtime, mut receiver) = crate::terminal::TerminalRuntime::test_with_channel(80, 24);
        app.terminal_runtimes.insert(terminal.clone(), runtime);
        let root = tab.terminal_id(tab.root_pane).unwrap().clone();
        let cwd = std::env::temp_dir();
        app.state.terminals.get_mut(&root).unwrap().cwd = cwd.clone();
        let prepared = app.prepare_tab_transfer(&params(&app, &[3])).unwrap();
        app.state.switch_tab(2);
        let before = serde_json::to_value(&snapshot(&app).workspaces[0].tabs[2]).unwrap();
        app.commit_tab_transfer(prepared).unwrap();
        let dest = &app.state.workspaces[1];
        assert_eq!(dest.identity_cwd, cwd);
        assert_eq!(app.state.active, Some(1));
        assert_eq!(app.state.selected, 1);
        assert_eq!(app.state.workspaces[0].active_tab, 1);
        assert_eq!(dest.focused_pane_id(), Some(pane));
        assert_eq!(dest.tabs[0].terminal_id(pane), Some(&terminal));
        app.lookup_runtime(1, pane)
            .unwrap()
            .0
            .try_send_bytes("test".into())
            .unwrap();
        assert_eq!(receiver.try_recv().unwrap(), "test");
        assert_eq!(
            serde_json::to_value(&snapshot(&app).workspaces[1].tabs[0]).unwrap(),
            before
        );
        app.state.assert_invariants_for_test();
    }

    #[test]
    fn tab_transfer_rejects_replaced_terminal_after_preparation() {
        let mut app = app();
        let request = params(&app, &[2, 3]);
        let prepared = app.prepare_tab_transfer(&request).unwrap();
        let tab = &mut app.state.workspaces[0].tabs[2];
        tab.panes
            .get_mut(&tab.root_pane)
            .unwrap()
            .attached_terminal_id = crate::terminal::TerminalId::alloc();
        app.state.ensure_test_terminals();
        let before = serde_json::to_value(snapshot(&app)).unwrap();
        assert_eq!(
            app.commit_tab_transfer(prepared).unwrap_err().code,
            "tab_transfer_stale"
        );
        assert_eq!(serde_json::to_value(snapshot(&app)).unwrap(), before);
        assert!(app.event_hub.events_after(0).is_empty());
        app.state.assert_invariants_for_test();
    }

    #[test]
    fn tab_transfer_invalid_or_failed_save() {
        let mut app = app();
        app.state
            .workspaces
            .push(Workspace::test_adversarial_identity_state());
        app.state.ensure_test_terminals();
        let before = serde_json::to_value(snapshot(&app)).unwrap();
        for positions in [&[][..], &[1, 2, 3], &[1, 1]] {
            assert!(app.prepare_tab_transfer(&params(&app, positions)).is_err());
        }
        let request = params(&app, &[3]);
        for label in [" ", "bad\nname", "\x1b"] {
            assert!(app
                .prepare_tab_transfer(&TabTransferParams {
                    label: label.into(),
                    ..request.clone()
                })
                .is_err());
        }
        let mut invalid = request.clone();
        invalid.workspace_id = "1".into();
        assert!(app.prepare_tab_transfer(&invalid).is_err());
        invalid = request.clone();
        invalid.tabs[0].tab_id = app.public_tab_id(1, 2).unwrap();
        assert!(app.prepare_tab_transfer(&invalid).is_err());
        invalid = request.clone();
        invalid.tabs[0].pane_ids.pop();
        assert!(app.prepare_tab_transfer(&invalid).is_err());
        invalid = request.clone();
        invalid.tabs[0].pane_ids[0] = request.tabs[0].pane_ids[1].clone();
        assert!(app.prepare_tab_transfer(&invalid).is_err());
        let id = app.parse_pane_id(&request.tabs[0].pane_ids[0]).unwrap().1;
        app.state.public_pane_id_aliases.insert("old:p1".into(), id);
        invalid = request.clone();
        invalid.tabs[0].pane_ids[0] = "old:p1".into();
        assert!(app.prepare_tab_transfer(&invalid).is_err());
        let prepared = app.prepare_tab_transfer(&request).unwrap();
        app.policy.persist_session = true;
        app.session_writer.lock().unwrap().saves_before_failure = Some(0);
        assert_eq!(
            app.commit_tab_transfer(prepared).unwrap_err().code,
            "session_save_failed"
        );
        assert_eq!(serde_json::to_value(snapshot(&app)).unwrap(), before);
        assert!(app.event_hub.events_after(0).is_empty());
        app.state.assert_invariants_for_test();
    }

    fn temp_dir() -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "herdr-tabs-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir(&dir).unwrap();
        dir
    }

    fn persistent_app(dir: &std::path::Path) -> (App, PathBuf) {
        let _guard = crate::config::test_config_env_lock().lock().unwrap();
        let original = std::env::var_os("XDG_CONFIG_HOME");
        std::env::set_var("XDG_CONFIG_HOME", dir);
        let path = crate::session::data_dir().join("session.json");
        let mut app = app();
        app.session_writer = std::sync::Arc::new(std::sync::Mutex::new(
            crate::persist::SessionWriter::new(true),
        ));
        if let Some(original) = original {
            std::env::set_var("XDG_CONFIG_HOME", original);
        } else {
            std::env::remove_var("XDG_CONFIG_HOME");
        }
        assert!(path.starts_with(dir));
        app.policy.persist_session = true;
        (app, path)
    }

    #[test]
    fn tab_transfer_refuses_protected_unloaded_session() {
        let dir = temp_dir();
        let (mut app, path) = persistent_app(&dir);
        let original = br#"{"version":999}"#;
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, original).unwrap();
        std::fs::write(path.with_file_name("session-backups"), b"blocks recovery").unwrap();
        let before = serde_json::to_value(snapshot(&app)).unwrap();
        let prepared = app.prepare_tab_transfer(&params(&app, &[1, 3])).unwrap();
        let result = app.commit_tab_transfer(prepared);
        assert!(app.session_writer.lock().unwrap().unloaded_held_back());
        assert_eq!(std::fs::read(&path).unwrap(), original);
        std::fs::remove_dir_all(dir).unwrap();
        assert_eq!(result.unwrap_err().code, "session_save_failed");
        assert_eq!(serde_json::to_value(snapshot(&app)).unwrap(), before);
        assert!(app.event_hub.events_after(0).is_empty());
        app.state.assert_invariants_for_test();
    }

    #[test]
    fn tab_transfer_defers_git_discovery() {
        let dir = temp_dir();
        std::fs::create_dir(dir.join(".git")).unwrap();
        std::fs::write(dir.join(".git/HEAD"), "ref: refs/heads/main\n").unwrap();
        let mut app = app();
        let tab = &app.state.workspaces[0].tabs[1];
        app.state
            .terminals
            .get_mut(tab.terminal_id(tab.root_pane).unwrap())
            .unwrap()
            .cwd = dir.clone();
        let prepared = app.prepare_tab_transfer(&params(&app, &[2])).unwrap();
        app.commit_tab_transfer(prepared).unwrap();
        std::fs::remove_dir_all(dir).unwrap();
        let dest = &app.state.workspaces[1];
        assert!(dest.branch().is_none());
        assert!(dest.git_space().is_none());
        assert!(app.git_identity_refresh_requested);
    }

    #[tokio::test]
    async fn tab_transfer_later_save_failure() {
        let dir = temp_dir();
        let (mut app, path) = persistent_app(&dir);
        app.session_writer.lock().unwrap().saves_before_failure = Some(1);
        let request = params(&app, &[3, 2]);
        let prepared = app.prepare_tab_transfer(&request).unwrap();
        let result = app.commit_tab_transfer(prepared).unwrap();
        assert!(app.state.session_dirty);
        let saved = || {
            serde_json::from_slice::<crate::persist::SessionSnapshot>(
                &std::fs::read(&path).unwrap(),
            )
            .unwrap()
        };
        let reserved = saved();
        assert_eq!(reserved.workspaces.len(), 1);
        assert_eq!(
            reserved.next_workspace_number,
            crate::workspace::public_workspace_number(&result.workspace_id).unwrap() as u64 + 1
        );
        assert!(app.prepare_tab_transfer(&request).is_err());
        app.session_writer.lock().unwrap().saves_before_failure = None;
        assert!(app.save_session_now());
        let (restored, _, _) = crate::persist::restore(
            &saved(),
            None,
            24,
            80,
            0,
            "__missing_test_shell__",
            crate::config::ShellModeConfig::NonLogin,
            false,
            app.event_tx.clone(),
            app.render_notify.clone(),
            app.render_dirty.clone(),
        );
        assert_eq!(restored.len(), 2);
        assert_eq!(restored[0].tabs.len(), 1);
        assert_eq!(restored[1].id, result.workspace_id);
        assert_eq!(restored[1].tabs.len(), 2);
        assert_eq!(restored[1].tabs[1].panes.len(), 3);
        for ws in restored {
            ws.assert_invariants_for_test();
        }
        std::fs::remove_dir_all(dir).unwrap();
    }
}
