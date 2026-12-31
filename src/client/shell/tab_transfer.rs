use super::*;
use crate::api::schema::{Method, ResponseResult, TabTransferParams, TabTransferSelection};
use crossterm::event::{MouseButton, MouseEvent, MouseEventKind};

#[derive(Debug)]
pub(super) struct TabTransferRow {
    selection: TabTransferSelection,
    pub(super) label: String,
    pub(super) detail: String,
    pub(super) checked: bool,
}

#[derive(Debug)]
pub(super) struct TabTransferPicker {
    endpoint: ClientEndpointId,
    boot_id: String,
    generation: Option<u64>,
    workspace_id: String,
    pub(super) rows: Vec<TabTransferRow>,
    pub(super) selected: usize,
    pub(super) name: TextEditor,
    pub(super) name_focused: bool,
    pub(super) request_id: Option<String>,
    pub(super) tabs: usize,
    pub(super) panes: usize,
}

impl TabTransferPicker {
    pub(super) fn fits(width: u16, height: u16) -> bool {
        width >= 22 && height >= 8
    }

    pub(super) fn invalid_reason(&self) -> Option<&'static str> {
        if self.tabs == 0 {
            Some("Select at least one tab")
        } else if self.tabs == self.rows.len() {
            Some("Leave at least one tab in this space")
        } else if self.name.trim().is_empty() {
            Some("Enter a space name")
        } else {
            None
        }
    }

    fn toggle(&mut self, index: usize) {
        let Some(row) = self.rows.get_mut(index) else {
            return;
        };
        self.name_focused = false;
        self.selected = index;
        row.checked = !row.checked;
        if row.checked {
            self.tabs += 1;
            self.panes += row.selection.pane_ids.len();
        } else {
            self.tabs -= 1;
            self.panes -= row.selection.pane_ids.len();
        }
    }

    fn navigate(&mut self, delta: isize) {
        self.name_focused = false;
        self.selected = self
            .selected
            .saturating_add_signed(delta)
            .min(self.rows.len() - 1);
    }
}

impl ClientShellState {
    pub(super) fn open_agent_transfer_menu(
        &mut self,
        endpoint: ClientEndpointId,
        pane_id: String,
        x: u16,
        y: u16,
    ) {
        if endpoint != self.active_endpoint_id {
            self.push_endpoint_notice(
                ClientEndpointNoticeKind::Rejected,
                "tab.transfer",
                "Move tabs unavailable",
                format!(
                    "Select {} before moving its tabs.",
                    self.endpoint_label(&endpoint)
                ),
            );
            return;
        }
        let Some(pane) = self
            .snapshot
            .as_deref()
            .and_then(|s| s.panes.iter().find(|p| p.pane_id == pane_id))
        else {
            return;
        };
        self.overlay = Some(ClientShellOverlay::ContextMenu(ClientContextMenuOverlay {
            target: ClientContextMenuTarget::Agent {
                tab_id: pane.tab_id.clone(),
            },
            x,
            y,
            highlighted: 0,
        }));
    }

    fn tab_transfer_available(&self) -> bool {
        self.endpoints.iter().any(|endpoint| {
            endpoint.endpoint_id == self.active_endpoint_id
                && endpoint.status == ClientEndpointStatus::Online
                && endpoint
                    .methods
                    .as_ref()
                    .is_some_and(|methods| methods.contains("tab.transfer"))
        })
    }

    pub(super) fn open_tab_transfer(&mut self, tab_id: String) {
        if !self.tab_transfer_available() {
            self.push_endpoint_notice(
                ClientEndpointNoticeKind::Rejected,
                "tab.transfer",
                "Move tabs unavailable",
                "This server has not advertised tab.transfer.",
            );
            return;
        }
        let Some(snapshot) = self.snapshot.as_deref() else {
            return;
        };
        let Some(target) = snapshot.tabs.iter().find(|t| t.tab_id == tab_id) else {
            return;
        };
        let Some(space) = snapshot
            .workspaces
            .iter()
            .find(|w| w.workspace_id == target.workspace_id)
        else {
            return;
        };
        let names: HashSet<_> = snapshot
            .workspaces
            .iter()
            .map(|ws| ws.label.as_str())
            .collect();
        let name = (2..)
            .map(|i| format!("{}-{i}", space.label))
            .find(|candidate| !names.contains(candidate.as_str()))
            .unwrap_or_default();
        // Freeze membership and presentation once. Repainting uses only visible rows.
        let agents: HashMap<_, _> = snapshot
            .agents
            .iter()
            .filter(|a| a.workspace_id == space.workspace_id)
            .map(|a| (a.pane_id.as_str(), a))
            .collect();
        let mut by_tab = HashMap::<_, Vec<_>>::new();
        for pane in snapshot
            .panes
            .iter()
            .filter(|p| p.workspace_id == space.workspace_id)
        {
            by_tab.entry(pane.tab_id.as_str()).or_default().push(pane);
        }
        let mut rows = Vec::new();
        for tab in snapshot
            .tabs
            .iter()
            .filter(|t| t.workspace_id == space.workspace_id)
        {
            let mut pane_ids = Vec::new();
            let mut labels = Vec::new();
            let mut topics = Vec::new();
            for pane in by_tab.remove(tab.tab_id.as_str()).unwrap_or_default() {
                pane_ids.push(pane.pane_id.clone());
                if let Some(agent) = agents.get(pane.pane_id.as_str()) {
                    labels.push(
                        agent
                            .display_agent
                            .as_deref()
                            .or(agent.name.as_deref())
                            .or(agent.agent.as_deref())
                            .unwrap_or("agent"),
                    );
                    let token = |key| {
                        agent.tokens.iter().find_map(|(name, text)| {
                            (name == key && !text.trim().is_empty()).then_some(text.as_str())
                        })
                    };
                    if let Some(topic) = token("quota_topic")
                        .or_else(|| token("session_title"))
                        .or(agent.terminal_title_stripped.as_deref())
                        .or(agent.terminal_title.as_deref())
                        .or(agent.title.as_deref())
                    {
                        topics.push(topic);
                    }
                } else {
                    labels.push(pane.label.as_deref().unwrap_or("shell"));
                }
            }
            let count = pane_ids.len();
            let position = rows.len() + 1;
            rows.push(TabTransferRow {
                selection: TabTransferSelection {
                    tab_id: tab.tab_id.clone(),
                    pane_ids,
                },
                label: format!("{position}  {}  {}", tab.label, topics.join(" · ")),
                detail: format!(
                    "{count} pane{}  {}",
                    if count == 1 { "" } else { "s" },
                    labels.join(" + ")
                ),
                checked: tab.tab_id == tab_id,
            });
        }
        let Some(selected) = rows.iter().position(|row| row.checked) else {
            return;
        };
        self.overlay = Some(ClientShellOverlay::TabTransfer(TabTransferPicker {
            endpoint: self.active_endpoint_id.clone(),
            boot_id: snapshot.boot_id.clone(),
            generation: self.active_snapshot_generation,
            workspace_id: space.workspace_id.clone(),
            panes: rows[selected].selection.pane_ids.len(),
            tabs: 1,
            rows,
            selected,
            name: TextEditor::new(&name, true),
            name_focused: false,
            request_id: None,
        }));
    }

    pub(super) fn submit_tab_transfer(&mut self, outcome: &mut ClientShellInput) {
        let Some(ClientShellOverlay::TabTransfer(picker)) = &self.overlay else {
            return;
        };
        if picker.request_id.is_some()
            || picker.invalid_reason().is_some()
            || self
                .last_composed_size
                .is_some_and(|(cols, rows)| !TabTransferPicker::fits(cols, rows))
        {
            return;
        }
        let Some(snapshot) = self.snapshot.as_deref() else {
            return;
        };
        if !self.tab_transfer_available()
            || self.active_endpoint_id != picker.endpoint
            || self.active_snapshot_generation != picker.generation
            || snapshot.boot_id != picker.boot_id
        {
            self.overlay = None;
            self.receive_endpoint_unavailable("Server changed. Select the tabs again.".into());
            return;
        }
        let method = Method::TabTransfer(TabTransferParams {
            workspace_id: picker.workspace_id.clone(),
            label: picker.name.trim().into(),
            tabs: picker
                .rows
                .iter()
                .filter(|row| row.checked)
                .map(|row| row.selection.clone())
                .collect(),
        });
        let kind = PendingEndpointKind::TabTransfer {
            revision: snapshot.revision,
        };
        if self.push_endpoint_method_with_kind(method, kind, outcome) {
            if let (
                Some(ClientShellOverlay::TabTransfer(picker)),
                Some(ClientShellAction::Endpoint { request, .. }),
            ) = (&mut self.overlay, outcome.actions.last())
            {
                picker.request_id = Some(request.id.clone());
            }
        }
    }

    pub(super) fn finish_tab_transfer(
        &mut self,
        request_id: &str,
        revision: u64,
        result: Result<ResponseResult, ClientShellEndpointError>,
    ) -> bool {
        let Some(ClientShellOverlay::TabTransfer(picker)) = &self.overlay else {
            return false;
        };
        if picker.request_id.as_deref() != Some(request_id)
            || picker.endpoint != self.active_endpoint_id
            || picker.generation != self.active_snapshot_generation
        {
            return false;
        }
        let error = match result {
            Ok(ResponseResult::TabTransfer { .. }) => None,
            Err(err)
                if !matches!(
                    err.code.as_deref(),
                    None | Some(
                        "endpoint_timeout"
                            | "endpoint_cancelled"
                            | "invalid_response"
                            | "server_unavailable"
                    )
                ) =>
            {
                Some(("Move rejected", err.message))
            }
            _ => {
                // Shell snapshots are pushed. Public tab IDs change on transfer, so absence alone cannot prove where they went.
                let message = if let Some(snapshot) =
                    self.snapshot.as_deref().filter(|s| s.revision > revision)
                {
                    let left = picker
                        .rows
                        .iter()
                        .filter(|row| {
                            row.checked
                                && snapshot.tabs.iter().any(|t| {
                                    t.workspace_id == picker.workspace_id
                                        && t.tab_id == row.selection.tab_id
                                })
                        })
                        .count();
                    format!(
                        "{left} of {} selected tabs remain in the source. Check both spaces before retrying.",
                        picker.tabs
                    )
                } else {
                    "Refresh and check both spaces before retrying.".into()
                };
                Some(("Move unconfirmed", message))
            }
        };
        self.overlay = None;
        if let Some((title, body)) = error {
            self.push_endpoint_notice(
                ClientEndpointNoticeKind::Rejected,
                "tab.transfer",
                title,
                body,
            );
        }
        true
    }

    pub(super) fn route_tab_transfer_key(
        &mut self,
        key: &crate::input::TerminalKey,
        outcome: &mut ClientShellInput,
    ) {
        let Some(ClientShellOverlay::TabTransfer(picker)) = &mut self.overlay else {
            return;
        };
        if picker.request_id.is_some() {
            return;
        }
        match key.code {
            KeyCode::Esc => self.overlay = None,
            KeyCode::Enter => self.submit_tab_transfer(outcome),
            KeyCode::Tab | KeyCode::BackTab => picker.name_focused = !picker.name_focused,
            KeyCode::Up => picker.navigate(-1),
            KeyCode::Down => picker.navigate(1),
            _ if picker.name_focused => {
                picker.name.handle_key(key);
            }
            KeyCode::Char(' ') => picker.toggle(picker.selected),
            _ => return,
        }
        outcome.repaint = true;
    }

    pub(super) fn route_tab_transfer_mouse(
        &mut self,
        mouse: MouseEvent,
        outcome: &mut ClientShellInput,
    ) {
        let Some(ClientShellOverlay::TabTransfer(picker)) = &mut self.overlay else {
            return;
        };
        if picker.request_id.is_some() {
            return;
        }
        let point = (mouse.column, mouse.row);
        match mouse.kind {
            MouseEventKind::ScrollUp => picker.navigate(-1),
            MouseEventKind::ScrollDown => picker.navigate(1),
            MouseEventKind::Down(MouseButton::Left) => {
                if contains(self.hits.overlay_cancel, point) {
                    self.overlay = None;
                } else if contains(self.hits.overlay_primary, point) {
                    self.submit_tab_transfer(outcome);
                } else if contains(self.hits.worktree_search, point) {
                    picker.name_focused = true;
                } else if let Some((_, index)) = self
                    .hits
                    .worktree_rows
                    .iter()
                    .find(|(rect, _)| contains(*rect, point))
                {
                    picker.toggle(*index);
                }
            }
            _ => return,
        }
        outcome.repaint = true;
    }
}
