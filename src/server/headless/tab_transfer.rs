use super::*;
use api::schema::{Method, ResponseResult, TabTransferResult};
use std::process::Stdio;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

const GUARD_TIMEOUT: Duration = Duration::from_secs(10);
const MAX_RESPONSE: u64 = 4096;
const DENIED: &str = "tab_transfer_guard_denied";

pub(super) struct PendingTransfer {
    sequence: u64,
    pub(super) deadline: Instant,
    origin: Option<(u64, u64)>,
    prepared: app::PreparedTransfer,
    id: String,
    respond_to: std::sync::mpsc::Sender<String>,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct GuardReply {
    v: u8,
    ready: bool,
}

pub(super) async fn check_guard(
    program: &Path,
    socket: &Path,
    payload: &[u8],
    deadline: Instant,
) -> io::Result<bool> {
    let mut command = tokio::process::Command::new(program);
    command
        .env("HERDR", std::env::current_exe()?)
        .env(api::SOCKET_PATH_ENV_VAR, socket)
        .env_remove(crate::session::SESSION_ENV_VAR)
        .env_remove("HERDR_CLIENT_SOCKET_PATH")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    crate::platform::configure_status_command(command.as_std_mut());
    let mut child = command.spawn()?;
    let mut group = crate::platform::StatusCommandGuard::new(&child)?;
    let mut stdin = child
        .stdin
        .take()
        .ok_or_else(|| io::Error::other("missing guard stdin"))?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| io::Error::other("missing guard stdout"))?;
    // The deadline covers blocked writes and inherited pipes even if the guard exits first.
    let operation = async {
        stdin.write_all(payload).await?;
        drop(stdin);
        let mut output = Vec::new();
        if stdout
            .take(MAX_RESPONSE + 1)
            .read_to_end(&mut output)
            .await?
            > MAX_RESPONSE as usize
        {
            return io::Result::Ok(false);
        }
        let status = child.wait().await?;
        // Serde also accepts a positional array for a struct. Require the guard's object.
        Ok(status.success()
            && output.trim_ascii_start().starts_with(b"{")
            && matches!(
                serde_json::from_slice(&output),
                Ok(GuardReply { v: 1, ready: true })
            ))
    };
    let result = tokio::time::timeout_at(deadline.into(), operation).await;
    group.terminate();
    if child.id().is_some() {
        child.kill().await?;
    }
    result.unwrap_or(Ok(false))
}

impl HeadlessServer {
    fn transfer_stopping(&self) -> bool {
        self.shutting_down
            || self.host_shutdown_requested()
            || self.handoff_in_progress
            || self.app.state.should_quit
            || self.should_quit.load(Ordering::Acquire)
    }

    pub(super) fn start_tab_transfer(
        &mut self,
        msg: api::ApiRequestMessage,
        client_id: Option<u64>,
    ) -> bool {
        if self.transfer_stopping() {
            Self::reject_api_request_for_shutdown(msg);
            return false;
        }
        let Method::TabTransfer(params) = &msg.request.method else {
            unreachable!()
        };
        let reject = |code, message: &str| {
            let _ = msg
                .respond_to
                .send(app::encode_error(msg.request.id.clone(), code, message));
            false
        };
        if self.pending_tab_transfer.is_some() {
            return reject(
                "tab_transfer_busy",
                "A tab transfer is already in progress.",
            );
        }
        let Some((program, socket)) = self
            .tab_move_guard
            .as_ref()
            .filter(|(program, _)| program.is_absolute())
        else {
            return reject(
                DENIED,
                "Set server.tab_move_guard to an absolute executable path and restart the server.",
            );
        };
        let prepared = match self.app.prepare_tab_transfer(params) {
            Ok(prepared) => prepared,
            Err(err) => return reject(err.code, err.message),
        };
        let Some(socket) = socket.to_str() else {
            return reject(DENIED, "The server socket cannot be passed to the guard.");
        };
        let mut payload = serde_json::json!({
            "v":1, "socket":socket, "workspace_id":prepared.workspace_id, "tabs":prepared.tabs,
        })
        .to_string()
        .into_bytes();
        payload.push(b'\n');
        let program = program.clone();
        let socket = PathBuf::from(socket);
        let origin = client_id.map(|id| (id, self.clients[&id].shell_surface_epoch));
        self.tab_transfer_sequence = self.tab_transfer_sequence.wrapping_add(1);
        let sequence = self.tab_transfer_sequence;
        let deadline = Instant::now() + GUARD_TIMEOUT;
        self.pending_tab_transfer = Some(PendingTransfer {
            sequence,
            deadline,
            origin,
            prepared,
            id: msg.request.id,
            respond_to: msg.respond_to,
        });
        let tx = self.server_event_tx.clone();
        tokio::spawn(async move {
            let ready = check_guard(&program, &socket, &payload, deadline)
                .await
                .unwrap_or(false);
            let _ = tx
                .send(ServerEvent::TabTransferChecked { sequence, ready })
                .await;
        });
        false
    }

    pub(super) fn finish_tab_transfer(&mut self, sequence: u64, ready: bool) -> bool {
        let Some(pending) = self
            .pending_tab_transfer
            .take_if(|p| p.sequence == sequence)
        else {
            return false;
        };
        let mut changed = self.drain_all_internal_events_with_forwarding();
        let origin_valid = pending.origin.is_none_or(|(id, epoch)| {
            self.clients
                .get(&id)
                .is_some_and(|c| c.is_active_shell_client() && c.shell_surface_epoch == epoch)
        });
        let response = if self.transfer_stopping() {
            app::encode_error(pending.id, "server_unavailable", "Server is shutting down.")
        } else if !ready || Instant::now() >= pending.deadline {
            app::encode_error(
                pending.id,
                DENIED,
                "Monitoring could not be confirmed. No tabs were moved.",
            )
        } else if !origin_valid {
            app::encode_error(
                pending.id,
                "tab_transfer_stale",
                "The requesting view changed. Select the tabs again.",
            )
        } else {
            let source = pending.prepared.workspace_id.clone();
            match self.app.commit_tab_transfer(pending.prepared) {
                Ok(transfer) => {
                    self.retarget_transferred_tabs(&source, &transfer);
                    changed = true;
                    app::encode_success(pending.id, ResponseResult::TabTransfer { transfer })
                }
                Err(err) => app::encode_error(pending.id, err.code, err.message),
            }
        };
        let _ = pending.respond_to.send(response);
        changed
    }

    fn retarget_transferred_tabs(&mut self, source: &str, transfer: &TabTransferResult) {
        for tab in &transfer.tabs {
            if let Some(owner) = self.tab_geometry_controllers.remove(&tab.previous_tab_id) {
                self.tab_geometry_controllers
                    .insert(tab.tab_id.clone(), owner);
            }
            if self.popup_owner_tab_id.as_ref() == Some(&tab.previous_tab_id) {
                self.popup_owner_tab_id = Some(tab.tab_id.clone());
            }
            for location in self
                .clients
                .values_mut()
                .filter_map(|c| c.shell_location.as_mut())
            {
                if location.active_tab_ids.get(source) != Some(&tab.previous_tab_id) {
                    continue;
                }
                location
                    .active_tab_ids
                    .insert(transfer.workspace_id.clone(), tab.tab_id.clone());
                if location.focused_workspace_id.as_deref() == Some(source) {
                    location.focus_workspace(transfer.workspace_id.clone());
                }
            }
        }
        self.reconcile_client_shell_locations();
        // Public IDs changed, but the same terminals are still focused.
        self.app.accept_current_focus_without_events();
        self.reapply_controlled_shell_tab_geometry(false);
    }
}
