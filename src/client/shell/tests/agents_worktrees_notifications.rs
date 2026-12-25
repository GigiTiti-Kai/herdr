use super::*;

#[test]
fn space_tab_overview_lists_background_projects_and_focuses_the_clicked_tab() {
    let mut projected = snapshot();
    projected.panes[0].git_context = Some(crate::protocol::ClientShellPaneGitContext {
        repo_key: "/scheduler/.git".into(),
        repo: "scheduler".into(),
        worktree: None,
    });
    let mut tab = projected.tabs[0].clone();
    tab.tab_id = "tab_shell".into();
    tab.label = "PowerShell".into();
    tab.custom_label = true;
    tab.focused = false;
    projected.tabs.push(tab);
    let mut tab = projected.tabs[0].clone();
    tab.tab_id = "tab_prompts".into();
    tab.label = "prompts-box".into();
    tab.custom_label = true;
    tab.focused = false;
    projected.tabs.push(tab);
    let mut tab = projected.tabs[0].clone();
    tab.tab_id = "tab_background".into();
    tab.number = 7;
    tab.label = "4".into();
    tab.focused = false;
    projected.tabs.push(tab);
    let mut pane = projected.panes[0].clone();
    pane.pane_id = "pane_background".into();
    pane.tab_id = "tab_background".into();
    pane.focused = false;
    pane.git_context.as_mut().unwrap().repo = "herdr".into();
    pane.git_context.as_mut().unwrap().repo_key = "/herdr/.git".into();
    projected.panes.push(pane);
    let mut state = ClientShellState::new(ClientShellConfig::from_config(&Config::default()));
    state.set_snapshot(Box::new(projected));
    state.set_pane_surface(surface());
    let frame = state.compose(120, 40).expect("frame");
    let body = state.hits.workspace_body;
    let (x, y) = cell_symbol_position(&frame, body, "herdr");
    cell_symbol_position(&frame, body, "scheduler");
    cell_symbol_position(&frame, body, "PowerShell");
    if let Some(path) = std::env::var_os("HERDR_TAB_OVERVIEW_PREVIEW") {
        std::fs::write(path, serde_json::to_vec(&frame.frame).unwrap()).unwrap();
    }
    let outcome = state.handle_raw_events(vec![RawInputEvent::Mouse(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: x,
        row: y,
        modifiers: KeyModifiers::empty(),
    })]);
    assert!(
        matches!(&outcome.actions[..], [ClientShellAction::Endpoint { request, .. }]
        if matches!(&request.method, crate::api::schema::Method::TabFocus(target) if target.tab_id == "tab_background"))
    );
    assert!(
        state.folded_workspaces.is_empty(),
        "tab clicks must not fold the workspace"
    );
    state.handle_raw_events(vec![RawInputEvent::Mouse(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Right),
        column: x,
        row: y,
        modifiers: KeyModifiers::empty(),
    })]);
    assert!(
        matches!(&state.overlay, Some(ClientShellOverlay::ContextMenu(menu))
        if matches!(&menu.target, ClientContextMenuTarget::Tab { tab_id, .. } if tab_id == "tab_background"))
    );
    state.overlay = None;
    let arrow = state.hits.workspaces[0].fold_toggle.expect("fold arrow");
    state.handle_raw_events(vec![RawInputEvent::Mouse(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: arrow.x,
        row: arrow.y,
        modifiers: KeyModifiers::empty(),
    })]);
    state.compose(120, 40).unwrap();
    assert!(state.hits.workspace_tabs.is_empty());
    assert!(state.folded_workspaces.contains("ws_1"));
}

#[test]
fn space_tab_overview_scrolls_long_lists_and_never_expands_inactive_spaces() {
    let mut projected = snapshot();
    projected.tabs.extend((2..=18).map(|number| ClientShellTab {
        tab_id: format!("tab_{number}"),
        workspace_id: "ws_1".into(),
        number,
        label: format!("task-{number}"),
        custom_label: true,
        zoomed: false,
        focused: false,
        agent_status: AgentStatus::Idle,
    }));
    let mut other = projected.workspaces[0].clone();
    other.workspace_id = "ws_other".into();
    other.label = "another-space".into();
    other.focused = false;
    projected.workspaces.push(other);
    projected.tabs.extend((1..=2).map(|number| ClientShellTab {
        tab_id: format!("other_{number}"),
        workspace_id: "ws_other".into(),
        number,
        label: "do-not-expand".into(),
        custom_label: true,
        zoomed: false,
        focused: false,
        agent_status: AgentStatus::Idle,
    }));
    let mut state = ClientShellState::new(ClientShellConfig::from_config(&Config::default()));
    state.set_snapshot(Box::new(projected));
    state.set_pane_surface(surface());
    state.compose(100, 20).unwrap();
    state.workspace_scroll = usize::MAX;
    let frame = state.compose(100, 20).unwrap();
    cell_symbol_position(&frame, state.hits.workspace_body, "task-18");
    assert!(!frame_text(&frame).contains("do-not-expand"));
    // Keyboard workspace navigation must also account for the inserted tab rows.
    state.mode = ClientShellMode::Navigate;
    state.navigate_workspace_id = state.navigation_target(&ClientEndpointId::Local, "ws_other");
    state.workspace_scroll = 0;
    state.reveal_navigation_workspace = true;
    let frame = state.compose(100, 20).unwrap();
    cell_symbol_position(&frame, state.hits.workspace_body, "another-space");
}

#[test]
fn mouse_hits_use_stable_workspace_tab_and_pane_ids() {
    let config = ClientShellConfig::from_config(&Config::default());
    let mut state = ClientShellState::new(config);
    state.set_snapshot(Box::new(snapshot()));
    state.set_pane_surface(surface());
    state.compose(106, 20).expect("composed frame");

    let workspace_down =
        state.handle_raw_events(vec![RawInputEvent::Mouse(crossterm::event::MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: 2,
            row: 2,
            modifiers: KeyModifiers::empty(),
        })]);
    assert!(workspace_down.actions.is_empty());
    let workspace =
        state.handle_raw_events(vec![RawInputEvent::Mouse(crossterm::event::MouseEvent {
            kind: MouseEventKind::Up(MouseButton::Left),
            column: 2,
            row: 2,
            modifiers: KeyModifiers::empty(),
        })]);
    assert!(workspace.requests.is_empty());
    let [ClientShellAction::Endpoint { request, .. }] = &workspace.actions[..] else {
        panic!("workspace click should use the endpoint API");
    };
    assert!(matches!(
        &request.method,
        crate::api::schema::Method::WorkspaceFocus(target)
            if target.workspace_id == "ws_1"
    ));

    let pane = state.handle_raw_events(vec![RawInputEvent::Mouse(crossterm::event::MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: 27,
        row: 1,
        modifiers: KeyModifiers::empty(),
    })]);
    assert!(pane.requests.is_empty());
    let [ClientShellAction::Endpoint { request, .. }] = &pane.actions[..] else {
        panic!("pane click should use the endpoint API");
    };
    assert!(matches!(
        &request.method,
        crate::api::schema::Method::PaneFocus(target) if target.pane_id == "pane_1"
    ));
}

#[test]
fn collapsed_workspace_jitter_remains_a_click() {
    let mut state = ClientShellState::new(ClientShellConfig::from_config(&Config::default()));
    state.sidebar_collapsed = true;
    state.set_snapshot(Box::new(snapshot()));
    state.set_pane_surface(surface());
    state.compose(106, 20).expect("collapsed sidebar");
    let workspace = state.hits.workspaces[0].rect;
    state.handle_raw_events(vec![RawInputEvent::Mouse(crossterm::event::MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: workspace.x,
        row: workspace.y,
        modifiers: KeyModifiers::empty(),
    })]);
    state.handle_raw_events(vec![RawInputEvent::Mouse(crossterm::event::MouseEvent {
        kind: MouseEventKind::Drag(MouseButton::Left),
        column: workspace.x + 1,
        row: workspace.y,
        modifiers: KeyModifiers::empty(),
    })]);
    assert!(state.chrome_drag.is_none());
    assert!(state.workspace_press.is_some());
    let release =
        state.handle_raw_events(vec![RawInputEvent::Mouse(crossterm::event::MouseEvent {
            kind: MouseEventKind::Up(MouseButton::Left),
            column: workspace.x + 1,
            row: workspace.y,
            modifiers: KeyModifiers::empty(),
        })]);
    assert!(matches!(
        &release.actions[..],
        [ClientShellAction::Endpoint { request, .. }]
            if matches!(
                &request.method,
                crate::api::schema::Method::WorkspaceFocus(target)
                    if target.workspace_id == "ws_1"
            )
    ));
}

#[test]
fn grouped_worktrees_render_parent_branch_and_indented_child() {
    let config = ClientShellConfig::from_config(&Config::default());
    let mut state = ClientShellState::new(config);
    let mut snapshot = snapshot();
    snapshot.workspaces[0].worktree = Some(ClientShellWorktree {
        key: "repo".into(),
        label: "repo".into(),
        is_linked_worktree: false,
    });
    snapshot.workspaces.push(ClientShellWorkspace {
        workspace_id: "ws_2".into(),
        active_tab_id: "tab_ws2".into(),
        new_workspace_cwd: "/repo/feature".into(),
        number: 2,
        label: "repo-feature".into(),
        custom_label: false,
        branch: Some("worktree/feature".into()),
        worktree_name: None,
        git_ahead_behind: None,
        tokens: Vec::new(),
        worktree: Some(ClientShellWorktree {
            key: "repo".into(),
            label: "repo".into(),
            is_linked_worktree: true,
        }),
        focused: false,
        agent_status: AgentStatus::Idle,
    });
    state.set_snapshot(Box::new(snapshot));
    state.set_pane_surface(surface());
    let frame = state.compose(106, 20).expect("composed frame");
    let text = frame
        .cells
        .chunks(frame.width as usize)
        .map(|row| {
            row.iter()
                .map(|cell| cell.symbol.as_str())
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("\n");
    assert!(text.contains("main"));
    assert!(text.contains("└─"));
    assert!(text.contains("feature"));

    let mut replacement = (**state.snapshot.as_ref().expect("snapshot")).clone();
    replacement.revision = 2;
    replacement.focused_workspace_id = Some("ws_2".into());
    replacement.workspaces[0].focused = false;
    replacement.workspaces[1].focused = true;
    replacement.workspaces[1].agent_status = AgentStatus::Blocked;
    let mut replacement_surface = surface();
    replacement_surface.projection_revision = 2;
    state.collapsed_groups.insert("repo".into());
    state.set_snapshot(Box::new(replacement));
    state.set_pane_surface(replacement_surface);
    let collapsed = state.compose(106, 20).expect("collapsed worktree group");
    let parent = state.hits.workspaces[0].rect;
    let status_cell = usize::from(parent.y) * usize::from(collapsed.width)
        + usize::from(parent.x.saturating_add(1));
    assert_eq!(
        collapsed.cells[status_cell].fg,
        crate::protocol::color_to_u32(state.config.palette.red)
    );

    let mut next = ClientShellInput::default();
    state.record_binding(
        crate::input::KeybindMatch::Action(crate::input::KeybindAction::NextWorkspace),
        &mut next,
    );
    assert!(matches!(
        &next.actions[..],
        [ClientShellAction::Endpoint { request, .. }]
            if matches!(
                &request.method,
                crate::api::schema::Method::WorkspaceFocus(target)
                    if target.workspace_id == "ws_1"
            )
    ));
}

#[test]
fn duplicate_repo_parents_remain_visible_and_focusable_when_collapsed() {
    for linked_child in [false, true] {
        let mut projected = snapshot();
        projected.workspaces[0].agent_status = AgentStatus::Idle;
        projected.workspaces[0].worktree = Some(ClientShellWorktree {
            key: "repo".into(),
            label: "repo".into(),
            is_linked_worktree: false,
        });
        let mut duplicate = projected.workspaces[0].clone();
        duplicate.workspace_id = "ws_duplicate".into();
        duplicate.label = "duplicate-repo".into();
        duplicate.focused = false;
        duplicate.agent_status = AgentStatus::Blocked;
        projected.workspaces.push(duplicate);
        if linked_child {
            let mut child = projected.workspaces[0].clone();
            child.workspace_id = "ws_child".into();
            child.focused = false;
            child.worktree.as_mut().unwrap().is_linked_worktree = true;
            projected.workspaces.push(child);
        }

        let mut state = ClientShellState::new(ClientShellConfig::from_config(&Config::default()));
        state.set_snapshot(Box::new(projected));
        state.set_pane_surface(surface());
        for collapsed in [false, true] {
            if collapsed {
                state.collapsed_groups.insert("repo".into());
            }
            let frame = state
                .compose(106, 24)
                .expect("duplicate repository parents");
            for workspace_id in ["ws_1", "ws_duplicate"] {
                let hit = state
                    .hits
                    .workspaces
                    .iter()
                    .find(|hit| hit.workspace_id == workspace_id)
                    .expect("repository parent remains visible");
                assert!(!hit.indented);
                assert_eq!(hit.group_toggle.is_some(), linked_child);
            }
            let parent = state.hits.workspaces[0].rect;
            let status_cell =
                usize::from(parent.y) * usize::from(frame.width) + usize::from(parent.x + 1);
            assert_ne!(
                frame.cells[status_cell].fg,
                crate::protocol::color_to_u32(state.config.palette.red)
            );
            assert_eq!(
                state
                    .hits
                    .workspaces
                    .iter()
                    .any(|hit| hit.workspace_id == "ws_child" && hit.indented),
                linked_child && !collapsed
            );
            let duplicate = state.hits.workspaces[1].rect;
            state.handle_raw_events(vec![RawInputEvent::Mouse(MouseEvent {
                kind: MouseEventKind::Down(MouseButton::Left),
                column: duplicate.x + 2,
                row: duplicate.y,
                modifiers: KeyModifiers::empty(),
            })]);
            let click = state.handle_raw_events(vec![RawInputEvent::Mouse(MouseEvent {
                kind: MouseEventKind::Up(MouseButton::Left),
                column: duplicate.x + 2,
                row: duplicate.y,
                modifiers: KeyModifiers::empty(),
            })]);
            assert!(matches!(click.actions.as_slice(),
                [ClientShellAction::Endpoint { request, .. }]
                    if matches!(&request.method, crate::api::schema::Method::WorkspaceFocus(target)
                        if target.workspace_id == "ws_duplicate")));
        }
        let original = state.snapshot.as_deref().unwrap().clone();
        for confirm_close in [false, true] {
            let mut restored = original.clone();
            restored.revision = state.snapshot.as_deref().unwrap().revision + 1;
            state.set_snapshot(Box::new(restored));
            state.config.confirm_close = confirm_close;
            state.open_workspace_context_menu("ws_duplicate".into(), 0, 0);
            let Some(ClientShellOverlay::ContextMenu(menu)) = state.overlay.as_ref() else {
                panic!("repository workspace context menu");
            };
            assert_eq!(menu.items()[1].label, "Close");
            assert_eq!(
                menu.items()
                    .iter()
                    .any(|item| matches!(item.action, ClientContextMenuAction::ToggleGroup)),
                linked_child
            );
            if linked_child {
                let mut replacement = original.clone();
                replacement.revision = state.snapshot.as_deref().unwrap().revision + 1;
                replacement
                    .workspaces
                    .retain(|workspace| workspace.workspace_id != "ws_1");
                state.set_snapshot(Box::new(replacement));
            }
            let mut close = ClientShellInput::default();
            state.activate_context_menu_item(1, &mut close);
            if confirm_close {
                assert!(close.actions.is_empty());
                assert!(matches!(state.overlay.as_ref(),
                    Some(ClientShellOverlay::ConfirmClose(confirm))
                        if confirm.title == "Close workspace?" && !confirm.close_group));
                close = state.handle_input_bytes(b"\r");
            }
            assert!(matches!(close.actions.as_slice(),
                [ClientShellAction::Endpoint { request, .. }]
                    if matches!(&request.method, crate::api::schema::Method::WorkspaceClose(params)
                        if params.workspace_id == "ws_duplicate" && !params.close_group)));
        }
    }
}

#[test]
fn workspace_click_waits_for_release_and_drag_reorders_by_stable_id() {
    let mut projected = snapshot();
    for index in 2..=3 {
        let mut workspace = projected.workspaces[0].clone();
        workspace.workspace_id = format!("ws_{index}");
        workspace.number = index;
        workspace.label = format!("workspace-{index}");
        workspace.focused = false;
        projected.workspaces.push(workspace);
    }
    let mut state = ClientShellState::new(ClientShellConfig::from_config(&Config::default()));
    state.set_snapshot(Box::new(projected));
    state.set_pane_surface(surface());
    state.compose(106, 24).expect("three workspaces");
    let first = state.hits.workspaces[0].rect;
    let third = state.hits.workspaces[2].rect;

    let down = state.handle_raw_events(vec![RawInputEvent::Mouse(crossterm::event::MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: first.x + 2,
        row: first.y,
        modifiers: KeyModifiers::empty(),
    })]);
    assert!(down.actions.is_empty());
    let drag = state.handle_raw_events(vec![RawInputEvent::Mouse(crossterm::event::MouseEvent {
        kind: MouseEventKind::Drag(MouseButton::Left),
        column: third.x + 2,
        row: third.bottom(),
        modifiers: KeyModifiers::empty(),
    })]);
    assert!(drag.repaint);
    assert!(matches!(
        state.chrome_drag,
        Some(ClientChromeDrag::Workspace {
            ref source_workspace_id,
            target: Some((None, _)),
        }) if source_workspace_id == "ws_1"
    ));
    let frame = state.compose(106, 24).expect("workspace drop indicator");
    assert!(frame
        .cells
        .chunks(frame.width as usize)
        .any(|row| row.iter().take(20).any(|cell| cell.symbol == "─")));

    let release =
        state.handle_raw_events(vec![RawInputEvent::Mouse(crossterm::event::MouseEvent {
            kind: MouseEventKind::Up(MouseButton::Left),
            column: third.x + 2,
            row: third.bottom(),
            modifiers: KeyModifiers::empty(),
        })]);
    assert!(matches!(
        &release.actions[..],
        [ClientShellAction::Endpoint { request, .. }]
            if matches!(
                &request.method,
                crate::api::schema::Method::WorkspaceMove(params)
                    if params.workspace_id == "ws_1" && params.insert_index == 3
            )
    ));

    state.compose(106, 24).expect("workspaces after drag");
    let second = state.hits.workspaces[1].rect;
    state.handle_raw_events(vec![RawInputEvent::Mouse(crossterm::event::MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: second.x + 2,
        row: second.y,
        modifiers: KeyModifiers::empty(),
    })]);
    let click = state.handle_raw_events(vec![RawInputEvent::Mouse(crossterm::event::MouseEvent {
        kind: MouseEventKind::Up(MouseButton::Left),
        column: second.x + 2,
        row: second.y,
        modifiers: KeyModifiers::empty(),
    })]);
    assert!(matches!(
        &click.actions[..],
        [ClientShellAction::Endpoint { request, .. }]
            if matches!(
                &request.method,
                crate::api::schema::Method::WorkspaceFocus(target)
                    if target.workspace_id == "ws_2"
            )
    ));
}

#[test]
fn duplicate_repo_parent_drag_does_not_target_its_own_move_block() {
    let mut projected = snapshot();
    projected.workspaces[0].worktree = Some(ClientShellWorktree {
        key: "repo".into(),
        label: "repo".into(),
        is_linked_worktree: false,
    });
    let mut other = projected.workspaces[0].clone();
    other.workspace_id = "ws_other".into();
    other.worktree = None;
    other.focused = false;
    let mut duplicate = projected.workspaces[0].clone();
    duplicate.workspace_id = "ws_duplicate".into();
    duplicate.focused = false;
    projected.workspaces.extend([other, duplicate]);
    let mut state = ClientShellState::new(ClientShellConfig::from_config(&Config::default()));
    state.set_snapshot(Box::new(projected));
    state.set_pane_surface(surface());
    state
        .compose(106, 24)
        .expect("separated repository parents");
    let source = state.hits.workspaces[0].rect;
    let target = state.hits.workspaces[2].rect;
    for (kind, rect, row) in [
        (MouseEventKind::Down(MouseButton::Left), source, source.y),
        (
            MouseEventKind::Drag(MouseButton::Left),
            target,
            target.y.saturating_sub(1),
        ),
    ] {
        state.handle_raw_events(vec![RawInputEvent::Mouse(MouseEvent {
            kind,
            column: rect.x + 2,
            row,
            modifiers: KeyModifiers::empty(),
        })]);
    }
    assert!(
        matches!(state.chrome_drag.as_ref(), Some(ClientChromeDrag::Workspace {
        target: Some((Some(workspace_id), _)), ..
    }) if workspace_id == "ws_duplicate")
    );
    let drop = state.handle_raw_events(vec![RawInputEvent::Mouse(MouseEvent {
        kind: MouseEventKind::Up(MouseButton::Left),
        column: target.x + 2,
        row: target.y.saturating_sub(1),
        modifiers: KeyModifiers::empty(),
    })]);
    assert!(drop.actions.is_empty());
}

#[test]
fn workspace_drag_moves_parent_worktree_as_one_block_and_rejects_child() {
    let mut projected = snapshot();
    projected.workspaces[0].worktree = Some(ClientShellWorktree {
        key: "repo".into(),
        label: "repo".into(),
        is_linked_worktree: false,
    });
    let mut child = projected.workspaces[0].clone();
    child.workspace_id = "ws_child".into();
    child.number = 2;
    child.label = "feature".into();
    child.focused = false;
    child.worktree = Some(ClientShellWorktree {
        key: "repo".into(),
        label: "repo".into(),
        is_linked_worktree: true,
    });
    let mut other = projected.workspaces[0].clone();
    other.workspace_id = "ws_other".into();
    other.number = 3;
    other.label = "other".into();
    other.focused = false;
    other.worktree = None;
    projected.workspaces.extend([child, other]);

    let mut state = ClientShellState::new(ClientShellConfig::from_config(&Config::default()));
    state.set_snapshot(Box::new(projected));
    state.set_pane_surface(surface());
    state.compose(106, 24).expect("worktree workspaces");
    assert!(state.hits.workspaces[1].indented);
    let parent = state.hits.workspaces[0].rect;
    let child = state.hits.workspaces[1].rect;
    let other = state.hits.workspaces[2].rect;

    state.handle_raw_events(vec![RawInputEvent::Mouse(crossterm::event::MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: parent.x + 2,
        row: parent.y,
        modifiers: KeyModifiers::empty(),
    })]);
    state.handle_raw_events(vec![RawInputEvent::Mouse(crossterm::event::MouseEvent {
        kind: MouseEventKind::Drag(MouseButton::Left),
        column: other.x + 2,
        row: other.bottom(),
        modifiers: KeyModifiers::empty(),
    })]);
    let moved = state.handle_raw_events(vec![RawInputEvent::Mouse(crossterm::event::MouseEvent {
        kind: MouseEventKind::Up(MouseButton::Left),
        column: other.x + 2,
        row: other.bottom(),
        modifiers: KeyModifiers::empty(),
    })]);
    assert!(matches!(
        &moved.actions[..],
        [ClientShellAction::Endpoint { request, .. }]
            if matches!(
                &request.method,
                crate::api::schema::Method::WorkspaceMoveBlock(params)
                    if params.workspace_ids == ["ws_1", "ws_child"]
                        && params.before_workspace_id.is_none()
            )
    ));

    state.compose(106, 24).expect("worktree child");
    state.handle_raw_events(vec![RawInputEvent::Mouse(crossterm::event::MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: child.x + 2,
        row: child.y,
        modifiers: KeyModifiers::empty(),
    })]);
    let dragging_child =
        state.handle_raw_events(vec![RawInputEvent::Mouse(crossterm::event::MouseEvent {
            kind: MouseEventKind::Drag(MouseButton::Left),
            column: other.x + 2,
            row: other.bottom(),
            modifiers: KeyModifiers::empty(),
        })]);
    assert!(dragging_child.actions.is_empty());
    assert!(state.chrome_drag.is_none());

    let mut projected = state.snapshot.as_deref().unwrap().clone();
    let mut duplicate = projected.workspaces[0].clone();
    duplicate.workspace_id = "ws_duplicate".into();
    duplicate.focused = false;
    projected.workspaces.push(duplicate);
    state = ClientShellState::new(ClientShellConfig::from_config(&Config::default()));
    state.set_snapshot(Box::new(projected));
    state.set_pane_surface(surface());
    state
        .compose(106, 24)
        .expect("repository block with duplicate root");
    let duplicate = state.hits.workspaces[1].rect;
    let other = state.hits.workspaces[3].rect;
    for (source, target_row, moving_duplicate) in [
        (other, duplicate.y.saturating_sub(1), false),
        (duplicate, other.bottom(), true),
    ] {
        state.handle_raw_events(vec![RawInputEvent::Mouse(MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: source.x + 2,
            row: source.y,
            modifiers: KeyModifiers::empty(),
        })]);
        state.handle_raw_events(vec![RawInputEvent::Mouse(MouseEvent {
            kind: MouseEventKind::Drag(MouseButton::Left),
            column: source.x + 2,
            row: target_row,
            modifiers: KeyModifiers::empty(),
        })]);
        let moved = state.handle_raw_events(vec![RawInputEvent::Mouse(MouseEvent {
            kind: MouseEventKind::Up(MouseButton::Left),
            column: source.x + 2,
            row: target_row,
            modifiers: KeyModifiers::empty(),
        })]);
        if moving_duplicate {
            assert!(matches!(moved.actions.as_slice(),
                [ClientShellAction::Endpoint { request, .. }]
                    if matches!(&request.method, crate::api::schema::Method::WorkspaceMoveBlock(params)
                        if params.workspace_ids == ["ws_duplicate", "ws_1", "ws_child"] && params.before_workspace_id.is_none())));
        } else {
            assert!(matches!(moved.actions.as_slice(),
                [ClientShellAction::Endpoint { request, .. }]
                    if matches!(&request.method, crate::api::schema::Method::WorkspaceMove(params)
                        if params.workspace_id == "ws_other" && params.insert_index == 0)));
        }
    }
}

#[test]
fn pane_cycle_last_and_agent_actions_resolve_to_stable_pane_ids() {
    let mut initial = snapshot();
    let mut second = initial.panes[0].clone();
    second.pane_id = "pane_2".into();
    second.focused = false;
    initial.panes.push(second);
    initial.agents = vec![
        ClientShellAgent {
            pane_id: "pane_1".into(),
            workspace_id: "ws_1".into(),
            tab_id: "tab_1".into(),
            name: Some("first".into()),
            display_agent: None,
            agent: None,
            title: None,
            terminal_title: None,
            terminal_title_stripped: None,
            agent_status: AgentStatus::Idle,
            state_change_seq: 1,
            state_labels: Vec::new(),
            tokens: Vec::new(),
            focused: true,
        },
        ClientShellAgent {
            pane_id: "pane_2".into(),
            workspace_id: "ws_1".into(),
            tab_id: "tab_1".into(),
            name: Some("second".into()),
            display_agent: None,
            agent: None,
            title: None,
            terminal_title: None,
            terminal_title_stripped: None,
            agent_status: AgentStatus::Idle,
            state_change_seq: 2,
            state_labels: Vec::new(),
            tokens: Vec::new(),
            focused: false,
        },
    ];
    let mut state = ClientShellState::new(ClientShellConfig::from_config(&Config::default()));
    state.set_snapshot(Box::new(initial.clone()));

    let mut cycle = ClientShellInput::default();
    state.record_binding(
        crate::input::KeybindMatch::Action(crate::input::KeybindAction::CyclePaneNext),
        &mut cycle,
    );
    let [ClientShellAction::Endpoint { request, .. }] = &cycle.actions[..] else {
        panic!("pane cycle should use endpoint API");
    };
    assert!(matches!(
        &request.method,
        crate::api::schema::Method::PaneFocus(target) if target.pane_id == "pane_2"
    ));

    let mut replacement = initial;
    replacement.revision = 2;
    replacement.focused_pane_id = Some("pane_2".into());
    replacement.panes[0].focused = false;
    replacement.panes[1].focused = true;
    state.set_snapshot(Box::new(replacement));
    let mut last = ClientShellInput::default();
    state.record_binding(
        crate::input::KeybindMatch::Action(crate::input::KeybindAction::LastPane),
        &mut last,
    );
    let [ClientShellAction::Endpoint { request, .. }] = &last.actions[..] else {
        panic!("last pane should use endpoint API");
    };
    assert!(matches!(
        &request.method,
        crate::api::schema::Method::PaneFocus(target) if target.pane_id == "pane_1"
    ));

    let mut agent = ClientShellInput::default();
    state.record_binding(
        crate::input::KeybindMatch::Action(crate::input::KeybindAction::FocusAgent(1)),
        &mut agent,
    );
    let [ClientShellAction::Endpoint { request, .. }] = &agent.actions[..] else {
        panic!("agent focus should use endpoint API");
    };
    assert!(matches!(
        &request.method,
        crate::api::schema::Method::PaneFocus(target) if target.pane_id == "pane_2"
    ));
}

#[test]
fn agent_sidebar_honors_priority_symbols_tokens_and_stable_hits() {
    let mut projected = snapshot();
    let mut second_pane = projected.panes[0].clone();
    second_pane.pane_id = "pane_2".into();
    second_pane.focused = false;
    projected.panes.push(second_pane);
    projected.agents = vec![
        ClientShellAgent {
            pane_id: "pane_1".into(),
            workspace_id: "ws_1".into(),
            tab_id: "tab_1".into(),
            name: Some("pi one".into()),
            display_agent: None,
            agent: Some("pi".into()),
            title: None,
            terminal_title: Some("first title".into()),
            terminal_title_stripped: Some("first".into()),
            agent_status: AgentStatus::Done,
            state_change_seq: 10,
            state_labels: Vec::new(),
            tokens: vec![("summary".into(), "review complete".into())],
            focused: true,
        },
        ClientShellAgent {
            pane_id: "pane_2".into(),
            workspace_id: "ws_1".into(),
            tab_id: "tab_1".into(),
            name: Some("pi two".into()),
            display_agent: None,
            agent: Some("pi".into()),
            title: None,
            terminal_title: Some("second title".into()),
            terminal_title_stripped: Some("second".into()),
            agent_status: AgentStatus::Blocked,
            state_change_seq: 20,
            state_labels: vec![("blocked".into(), "needs input".into())],
            tokens: vec![("summary".into(), "waiting for Can".into())],
            focused: false,
        },
    ];
    let mut config = Config::default();
    config.ui.agent_panel_sort = crate::config::AgentPanelSortConfig::Priority;
    config.ui.status_indicators = crate::config::StatusIndicatorStyle::Symbols;
    config.ui.sidebar.agents.rows = vec![vec![crate::config::AgentSidebarToken::Agent]];
    config.ui.sidebar.agents.rows_by_agent.insert(
        "pi".into(),
        vec![
            vec![
                crate::config::AgentSidebarToken::StateIcon,
                crate::config::AgentSidebarToken::StateText,
            ],
            vec![
                crate::config::AgentSidebarToken::Agent,
                crate::config::AgentSidebarToken::Custom("summary".into()),
            ],
        ],
    );
    let mut state = ClientShellState::new(ClientShellConfig::from_config(&config));
    state.set_snapshot(Box::new(projected));
    state.set_pane_surface(surface());

    let frame = state.compose(106, 30).expect("agent sidebar frame");
    let text = frame
        .cells
        .chunks(frame.width as usize)
        .map(|row| {
            row.iter()
                .map(|cell| cell.symbol.as_str())
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("\n");
    assert!(text.contains("× needs input"), "frame: {text}");
    assert!(text.contains("pi two"), "frame: {text}");
    assert!(text.contains("waiting for"), "frame: {text}");
    assert_eq!(
        state
            .hits
            .agents
            .first()
            .map(|(_, pane_id)| pane_id.as_str()),
        Some("pane_2")
    );

    let first = state.hits.agents[0].0;
    let click = state.handle_raw_events(vec![RawInputEvent::Mouse(crossterm::event::MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: first.x,
        row: first.y,
        modifiers: KeyModifiers::empty(),
    })]);
    let [ClientShellAction::Endpoint { request, .. }] = &click.actions[..] else {
        panic!("agent row should focus through endpoint API");
    };
    assert!(matches!(
        &request.method,
        crate::api::schema::Method::PaneFocus(target) if target.pane_id == "pane_2"
    ));

    state.compose(106, 10).expect("short agent sidebar frame");
    assert_eq!(
        state
            .hits
            .agents
            .first()
            .map(|(_, pane_id)| pane_id.as_str()),
        Some("pane_2")
    );
    let body = state.hits.agent_body;
    state.handle_raw_events(vec![RawInputEvent::Mouse(crossterm::event::MouseEvent {
        kind: MouseEventKind::ScrollDown,
        column: body.x,
        row: body.y,
        modifiers: KeyModifiers::empty(),
    })]);
    state
        .compose(106, 10)
        .expect("scrolled agent sidebar frame");
    assert_eq!(
        state
            .hits
            .agents
            .first()
            .map(|(_, pane_id)| pane_id.as_str()),
        Some("pane_1")
    );

    state.sidebar_collapsed = true;
    let compact = state.compose(106, 30).expect("compact agent sidebar frame");
    let blocked = state
        .hits
        .agents
        .iter()
        .find(|(_, pane_id)| pane_id == "pane_2")
        .expect("blocked compact agent")
        .0;
    let row_start = blocked.y as usize * compact.width as usize + blocked.x as usize;
    assert_ne!(compact.cells[row_start].fg, compact.cells[row_start + 2].fg);
    assert_eq!(compact.cells[row_start].bg, compact.cells[row_start + 2].bg);
}

const FOOTER_LONG: &str = "Y1-zzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzz";

fn footer_agent(
    pane_id: &str,
    status: AgentStatus,
    state_change_seq: u64,
    tokens: &[(&str, &str)],
) -> ClientShellAgent {
    ClientShellAgent {
        pane_id: pane_id.into(),
        workspace_id: "ws_1".into(),
        tab_id: "tab_1".into(),
        name: Some(format!("agent {pane_id}")),
        display_agent: None,
        agent: Some("pi".into()),
        title: None,
        terminal_title: None,
        terminal_title_stripped: None,
        agent_status: status,
        state_change_seq,
        state_labels: Vec::new(),
        tokens: tokens
            .iter()
            .map(|(name, value)| (name.to_string(), value.to_string()))
            .collect(),
        focused: pane_id == "pane_1",
    }
}

/// pane_2 (blocked) sorts first under Priority; pane_1 (idle) has the rest.
fn footer_shell() -> ClientShellState {
    footer_shell_with(|_| {})
}

fn footer_shell_with(configure: impl FnOnce(&mut Config)) -> ClientShellState {
    let mut projected = snapshot();
    let mut second_pane = projected.panes[0].clone();
    second_pane.pane_id = "pane_2".into();
    second_pane.focused = false;
    projected.panes.push(second_pane);
    projected.agents = vec![
        footer_agent(
            "pane_1",
            AgentStatus::Idle,
            10,
            &[
                ("acct", "IDLE"),
                ("reset", "2d2h"),
                ("x", "X1"),
                ("y", FOOTER_LONG),
                ("gap", "\u{2800}"),
            ],
        ),
        footer_agent(
            "pane_2",
            AgentStatus::Blocked,
            20,
            &[("title", "quota"), ("acct", "BLOCKED")],
        ),
    ];
    let custom = |name: &str| crate::config::AgentSidebarToken::Custom(name.into());
    let mut config = Config::default();
    config.ui.agent_panel_sort = crate::config::AgentPanelSortConfig::Priority;
    config.ui.sidebar.agents.rows = vec![vec![crate::config::AgentSidebarToken::Agent]];
    config.ui.sidebar.agents.footer = vec![
        vec![custom("title")],
        vec![custom("acct"), custom("reset")],
        vec![custom("x"), custom("y")],
    ];
    configure(&mut config);
    let mut state = ClientShellState::new(ClientShellConfig::from_config(&config));
    state.set_snapshot(Box::new(projected));
    state.set_pane_surface(surface());
    state
}

fn cell_text(frame: &crate::protocol::FrameData, x: u16, y: u16) -> &str {
    frame.cells[y as usize * frame.width as usize + x as usize]
        .symbol
        .as_str()
}

fn sidebar_line(frame: &crate::protocol::FrameData, area: Rect, y: u16) -> String {
    (area.x..area.right())
        .map(|x| cell_text(frame, x, y))
        .collect::<String>()
        .trim()
        .to_string()
}

#[test]
fn agent_footer_pins_whole_rows_from_the_first_resolving_agent() {
    let mut state = footer_shell();
    let frame = state.compose(106, 30).expect("footer frame");
    let body = state.hits.agent_body;
    let toggle = state.hits.sidebar_toggle;

    assert_eq!(
        body.bottom() + 3,
        toggle.bottom(),
        "footer owns the last three panel rows"
    );
    let lines = (body.bottom()..toggle.bottom())
        .map(|y| sidebar_line(&frame, body, y))
        .collect::<Vec<_>>();
    assert_eq!(lines[0], "quota");
    assert_eq!(
        lines[1], "BLOCKED",
        "pane_2 supplies the whole row; 2d2h must not mix in"
    );
    assert!(
        lines[2].starts_with("X1 Y1-"),
        "single-space join: {lines:?}"
    );
    let text = frame_text(&frame);
    assert!(
        !text.contains("IDLE") && !text.contains("2d2h"),
        "frame: {text}"
    );

    assert_eq!(cell_text(&frame, toggle.x, toggle.y), "«");
    assert_eq!(cell_text(&frame, toggle.x - 1, toggle.y), " ");
    assert!(!state.hits.agents.is_empty());
    assert!(state
        .hits
        .agents
        .iter()
        .all(|(rect, _)| rect.bottom() <= body.bottom()));

    let click = state.handle_raw_events(vec![RawInputEvent::Mouse(crossterm::event::MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: body.x + 1,
        row: body.bottom(),
        modifiers: KeyModifiers::empty(),
    })]);
    assert!(
        click.actions.is_empty(),
        "footer rows are not clickable without footer_plugin_action"
    );

    state.sidebar_collapsed = true;
    let compact = state.compose(106, 30).expect("compact frame");
    assert!(!frame_text(&compact).contains("quota"));
}

fn left_click(state: &mut ClientShellState, column: u16, row: u16) -> ClientShellInput {
    state.handle_raw_events(vec![RawInputEvent::Mouse(crossterm::event::MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column,
        row,
        modifiers: KeyModifiers::empty(),
    })])
}

#[test]
fn agent_footer_click_invokes_the_configured_plugin_action() {
    let mut state = footer_shell_with(|config| {
        config.ui.sidebar.agents.footer_plugin_action = Some("herdr-agent-quota.refresh".into());
    });
    state.compose(106, 30).expect("footer frame");
    let body = state.hits.agent_body;
    let toggle = state.hits.sidebar_toggle;
    let footer = state.hits.agent_footer;
    assert_eq!(
        (footer.y, footer.bottom()),
        (body.bottom(), toggle.bottom())
    );
    assert_eq!((footer.x, footer.width), (body.x, body.width));

    for row in footer.y..footer.bottom() {
        let click = left_click(&mut state, body.x + 1, row);
        let [ClientShellAction::Endpoint { request, .. }] = &click.actions[..] else {
            panic!(
                "row {row}: expected one endpoint request, got {:?}",
                click.actions
            );
        };
        let crate::api::schema::Method::PluginActionInvoke(params) = &request.method else {
            panic!("row {row}: expected plugin.action.invoke");
        };
        assert_eq!(params.action_id, "herdr-agent-quota.refresh");
        assert_eq!(params.plugin_id, None);
        assert_eq!(params.context, None);
    }

    let above = left_click(&mut state, body.x + 1, body.bottom() - 1);
    assert!(
        !above.actions.iter().any(|action| matches!(
            action,
            ClientShellAction::Endpoint { request, .. }
                if matches!(request.method, crate::api::schema::Method::PluginActionInvoke(_))
        )),
        "the agent list above the footer keeps its own click"
    );

    let toggle_click = left_click(&mut state, toggle.x, toggle.y);
    assert!(
        !toggle_click
            .actions
            .iter()
            .any(|action| matches!(action, ClientShellAction::Endpoint { .. })),
        "the collapse toggle in the last footer row wins"
    );
    assert!(state.sidebar_collapsed);
}

#[test]
fn agent_footer_click_needs_mouse_capture_and_a_nonblank_action() {
    for configure in [
        (|config: &mut Config| {
            config.ui.sidebar.agents.footer_plugin_action = Some("  ".into());
        }) as fn(&mut Config),
        |config: &mut Config| {
            config.ui.sidebar.agents.footer_plugin_action = Some("example.refresh".into());
            config.ui.mouse_capture = false;
        },
    ] {
        let mut state = footer_shell_with(configure);
        state.compose(106, 30).expect("footer frame");
        assert_eq!(state.hits.agent_footer, Rect::default());
        let body = state.hits.agent_body;
        let click = left_click(&mut state, body.x + 1, body.bottom());
        assert!(click.actions.is_empty(), "footer stays inert");
        assert!(
            state.agent_footer_flash_until.is_none(),
            "no flash without an action"
        );
    }
}

#[test]
fn agent_footer_click_flashes_the_footer_briefly() {
    let mut state = footer_shell_with(|config| {
        config.ui.sidebar.agents.footer_plugin_action = Some("herdr-agent-quota.refresh".into());
    });
    state.compose(106, 30).expect("footer frame");
    let footer = state.hits.agent_footer;
    let reversed = |frame: &crate::protocol::FrameData, y: u16| {
        (footer.x..footer.right()).all(|x| {
            frame.cells[y as usize * frame.width as usize + x as usize].modifier
                & Modifier::REVERSED.bits()
                != 0
        })
    };
    let before = state.compose(106, 30).expect("footer frame");
    assert!(!reversed(&before, footer.y));

    let click = left_click(&mut state, footer.x + 1, footer.y);
    assert!(click.repaint);
    let flashing = state.compose(106, 30).expect("flash frame");
    for row in footer.y..footer.bottom() {
        assert!(reversed(&flashing, row), "footer row {row} is highlighted");
    }
    assert!(!reversed(&flashing, footer.y - 1), "the agent list is not");

    let until = state.agent_footer_flash_until.expect("flash deadline");
    assert!(
        state.timer_delay(until - std::time::Duration::from_millis(50))
            <= std::time::Duration::from_millis(50)
    );
    assert!(!state.tick_agent_footer_flash(until - std::time::Duration::from_millis(1)));
    assert!(
        state.tick_agent_footer_flash(until),
        "expiry asks for a repaint"
    );
    let after = state.compose(106, 30).expect("frame after flash");
    assert!(!reversed(&after, footer.y));
}

#[test]
fn agent_footer_click_on_a_server_without_plugin_actions_shows_a_notice() {
    let mut state = footer_shell_with(|config| {
        config.ui.sidebar.agents.footer_plugin_action = Some("example.refresh".into());
    });
    state.set_endpoint_methods(Some(vec!["pane.focus".into()]));
    state.compose(106, 30).expect("footer frame");
    let body = state.hits.agent_body;

    let click = left_click(&mut state, body.x + 1, body.bottom());

    assert!(click.actions.is_empty());
    let notice = state
        .visible_endpoint_notice
        .as_ref()
        .expect("unsupported action notice");
    assert_eq!(notice.key.kind, ClientEndpointNoticeKind::Unsupported);
    assert_eq!(notice.key.code, "plugin.action.invoke");
    assert!(state.endpoint_error.is_none());
    assert!(
        state.agent_footer_flash_until.is_none(),
        "an action that was not sent does not flash"
    );
}

#[test]
fn agent_footer_rows_no_agent_reports_come_from_workspace_tokens() {
    let mut projected = snapshot();
    projected.agents = vec![footer_agent(
        "pane_1",
        AgentStatus::Idle,
        10,
        &[("acct", "PANE")],
    )];
    projected.workspaces[0].tokens = vec![
        ("acct".into(), "WS-ACCT".into()),
        ("idle_family".into(), "WS-ONLY".into()),
    ];
    let custom = |name: &str| crate::config::AgentSidebarToken::Custom(name.into());
    let mut config = Config::default();
    config.ui.sidebar.agents.rows = vec![vec![crate::config::AgentSidebarToken::Agent]];
    config.ui.sidebar.agents.footer = vec![vec![custom("acct")], vec![custom("idle_family")]];
    let mut state = ClientShellState::new(ClientShellConfig::from_config(&config));
    state.set_snapshot(Box::new(projected));
    state.set_pane_surface(surface());

    let frame = state.compose(106, 30).expect("footer frame");
    let body = state.hits.agent_body;
    let lines = (body.bottom()..state.hits.sidebar_toggle.bottom())
        .map(|y| sidebar_line(&frame, body, y))
        .collect::<Vec<_>>();
    assert_eq!(lines[0], "PANE", "an agent's value wins over the workspace");
    assert!(lines[1].starts_with("WS-ONLY "), "{lines:?}");
    assert_eq!(lines.len(), 2);
}

#[test]
fn agent_footer_drops_top_rows_first_and_keeps_two_list_rows() {
    let mut state = footer_shell();
    let expected = ["quota", "BLOCKED", "X1"];
    let mut partially_capped = false;
    for height in 8..=30 {
        let Some(frame) = state.compose(106, height) else {
            continue;
        };
        if state.hits.agents.is_empty() {
            continue;
        }
        let body = state.hits.agent_body;
        let footer_rows = state.hits.sidebar_toggle.bottom() - body.bottom();
        assert!(footer_rows <= 3, "height {height}");
        if footer_rows > 0 {
            assert!(body.height >= 2, "height {height}: {body:?}");
        }
        if body.height + footer_rows >= 5 {
            assert_eq!(footer_rows, 3, "height {height}");
        }
        let lines = (body.bottom()..body.bottom() + footer_rows)
            .map(|y| sidebar_line(&frame, body, y))
            .collect::<Vec<_>>();
        for (line, want) in lines.iter().zip(&expected[3 - usize::from(footer_rows)..]) {
            assert!(line.starts_with(want), "height {height}: {lines:?}");
        }
        partially_capped |= (1..3).contains(&footer_rows);
    }
    assert!(
        partially_capped,
        "some height must show a partially capped footer"
    );
}

/// Forty one-line idle agents named "agent pane_N", with pane_1 focused.
fn pinned_snapshot() -> ClientShellSnapshot {
    let mut projected = snapshot();
    let template = projected.panes[0].clone();
    projected.panes = (1..=40)
        .map(|index| {
            let mut pane = template.clone();
            pane.pane_id = format!("pane_{index}");
            pane.focused = index == 1;
            pane
        })
        .collect();
    projected.agents = (1..=40)
        .map(|index| footer_agent(&format!("pane_{index}"), AgentStatus::Idle, index, &[]))
        .collect();
    projected
}

fn pinned_shell_with(
    pinned: &[&str],
    configure: impl FnOnce(&mut Config, &mut ClientShellSnapshot),
) -> ClientShellState {
    let mut projected = pinned_snapshot();
    let mut config = Config::default();
    config.ui.sidebar.agents.rows = vec![vec![crate::config::AgentSidebarToken::Agent]];
    config.ui.sidebar.agents.pinned = pinned.iter().map(|name| name.to_string()).collect();
    configure(&mut config, &mut projected);
    let mut state = ClientShellState::new(ClientShellConfig::from_config(&config));
    state.set_snapshot(Box::new(projected));
    state.set_pane_surface(surface());
    state
}

fn pinned_shell(pinned: &[&str]) -> ClientShellState {
    pinned_shell_with(pinned, |_, _| {})
}

fn agent_hit_ids(state: &ClientShellState) -> Vec<&str> {
    state
        .hits
        .agents
        .iter()
        .map(|(_, pane_id)| pane_id.as_str())
        .collect()
}

fn focused_pane_target(input: &ClientShellInput) -> &str {
    let [ClientShellAction::Endpoint { request, .. }] = &input.actions[..] else {
        panic!("expected one endpoint request, got {:?}", input.actions);
    };
    let crate::api::schema::Method::PaneFocus(target) = &request.method else {
        panic!("expected pane.focus");
    };
    &target.pane_id
}

#[test]
fn pinned_agents_hold_their_rows_under_the_heading_while_the_list_scrolls() {
    let mut state = pinned_shell(&["agent pane_30", "agent pane_7"]);
    let frame = state.compose(106, 30).expect("pinned frame");
    let list_top = state.hits.agent_sort_toggle.y + 2;
    let pinned = state.hits.agents[..2].to_vec();
    assert_eq!(
        [pinned[0].1.as_str(), pinned[1].1.as_str()],
        ["pane_30", "pane_7"],
        "config order, not panel order"
    );
    assert_eq!((pinned[0].0.y, pinned[1].0.y), (list_top, list_top + 1));
    let body = state.hits.agent_body;
    assert_eq!(body.y, list_top + 3, "two pinned rows and one separator");
    assert_eq!(sidebar_line(&frame, body, list_top), "agent pane_30");
    assert_eq!(sidebar_line(&frame, body, list_top + 1), "agent pane_7");
    assert_eq!(
        sidebar_line(&frame, body, list_top + 2),
        "─".repeat(body.width as usize)
    );

    assert!(state.hits.agent_max_scroll > 0, "the rest must overflow");
    for scroll in [1, 5, usize::MAX] {
        state.agent_scroll = scroll;
        let frame = state.compose(106, 30).expect("scrolled frame");
        assert_eq!(state.hits.agents[..2], pinned, "scroll {scroll}");
        assert_eq!(state.hits.agent_body, body, "scroll {scroll}");
        assert_eq!(sidebar_line(&frame, body, list_top), "agent pane_30");
    }
    assert_eq!(state.agent_scroll, state.hits.agent_max_scroll);
}

#[test]
fn pinned_agents_never_repeat_in_the_scrolled_list() {
    let mut state = pinned_shell(&["agent pane_30", "agent pane_7"]);
    state.compose(106, 30).expect("pinned frame");
    let mut listed = std::collections::BTreeSet::new();
    for scroll in 0..=state.hits.agent_max_scroll {
        state.agent_scroll = scroll;
        state.compose(106, 30).expect("scrolled frame");
        let ids = agent_hit_ids(&state);
        assert_eq!(ids[..2], ["pane_30", "pane_7"]);
        assert!(
            !ids[2..].iter().any(|id| ["pane_30", "pane_7"].contains(id)),
            "scroll {scroll}: {ids:?}"
        );
        listed.extend(ids[2..].iter().map(|id| id.to_string()));
    }
    assert_eq!(listed.len(), 38, "every other agent stays reachable");
}

#[test]
fn clicking_a_pinned_agent_focuses_its_pane_while_the_list_is_scrolled() {
    let mut state = pinned_shell(&["agent pane_30"]);
    state.agent_scroll = 4;
    state.compose(106, 30).expect("pinned frame");
    let (rect, _) = state.hits.agents[0];
    let click = left_click(&mut state, rect.x + 1, rect.y);
    assert_eq!(focused_pane_target(&click), "pane_30");
}

#[test]
fn empty_or_unmatched_pinned_leaves_the_agent_panel_untouched() {
    let mut empty = pinned_shell(&[]);
    let mut unmatched = pinned_shell(&["nobody"]);
    for scroll in [0, 5] {
        empty.agent_scroll = scroll;
        unmatched.agent_scroll = scroll;
        let frame = empty.compose(106, 30).expect("empty frame");
        let other = unmatched.compose(106, 30).expect("unmatched frame");
        assert_eq!(frame_text(&frame), frame_text(&other));
        assert_eq!(empty.hits.agents, unmatched.hits.agents);
        assert_eq!(empty.hits.agent_body, unmatched.hits.agent_body);
        assert_eq!(empty.hits.agent_pinned_rows, 0);
        assert_eq!(
            empty.hits.agent_body.y,
            empty.hits.agent_sort_toggle.y + 2,
            "the list starts where it always did"
        );
        assert_eq!(empty.hits.agents[0].1, format!("pane_{}", scroll + 1));
    }
}

#[test]
fn pinned_agents_fall_back_to_the_plain_list_when_the_panel_is_too_short() {
    let mut state = pinned_shell(&["agent pane_30", "agent pane_7", "agent pane_9"]);
    let (mut held, mut fell_back) = (false, false);
    for height in 8..=60 {
        if state.compose(106, height).is_none() || state.hits.agents.is_empty() {
            continue;
        }
        let toggle_y = state.hits.agent_sort_toggle.y;
        let panel_height = state.hits.sidebar_toggle.bottom() - (toggle_y - 1);
        // Three header rows, three pinned rows, a separator and the list's two rows.
        if panel_height >= 9 {
            assert_eq!(state.hits.agent_pinned_rows, 3, "height {height}");
            assert_eq!(state.hits.agent_body.y, toggle_y + 2 + 4, "height {height}");
            assert!(state.hits.agent_body.height >= 2, "height {height}");
            held = true;
        } else {
            assert_eq!(state.hits.agent_pinned_rows, 0, "height {height}");
            assert_eq!(state.hits.agent_body.y, toggle_y + 2, "height {height}");
            assert_eq!(
                state.hits.agents[0].1, "pane_30",
                "order stays pinned-first"
            );
            fell_back = true;
        }
    }
    assert!(held && fell_back, "the sweep must cross the threshold");
}

#[test]
fn agent_keys_follow_the_pinned_order_and_reveal_rows_of_the_scrolled_list() {
    let mut state = pinned_shell(&["agent pane_30", "agent pane_7"]);
    state.compose(106, 30).expect("pinned frame");

    let mut first = ClientShellInput::default();
    state.record_binding(
        crate::input::KeybindMatch::Action(crate::input::KeybindAction::FocusAgent(0)),
        &mut first,
    );
    assert_eq!(focused_pane_target(&first), "pane_30");

    // pane_1 is focused at index 2 of pane_30, pane_7, pane_1, pane_2, ...
    state.agent_scroll = state.hits.agent_max_scroll;
    state.compose(106, 30).expect("scrolled frame");
    assert!(!agent_hit_ids(&state).contains(&"pane_2"));
    let mut next = ClientShellInput::default();
    state.record_binding(
        crate::input::KeybindMatch::Action(crate::input::KeybindAction::NextAgent),
        &mut next,
    );
    assert_eq!(focused_pane_target(&next), "pane_2");
    state.compose(106, 30).expect("revealed frame");
    assert_eq!(
        state.agent_scroll, 1,
        "pane_2 is row 1 of the scrolled list"
    );
    assert!(agent_hit_ids(&state).contains(&"pane_2"));
}

#[test]
fn pinned_agents_lead_priority_and_agent_view_orders() {
    let mut state = pinned_shell_with(&["agent pane_7"], |config, projected| {
        config.ui.agent_panel_sort = crate::config::AgentPanelSortConfig::Priority;
        projected.agents[19].agent_status = AgentStatus::Blocked;
    });
    state.compose(106, 30).expect("priority frame");
    assert_eq!(agent_hit_ids(&state)[..2], ["pane_7", "pane_20"]);

    // The view decides who is listed: a pinned agent outside it stays out, and a
    // view holding only pinned agents is not "no matching agents".
    let mut state = pinned_shell_with(&["agent pane_7", "agent pane_3"], |_, projected| {
        projected.agent_view_label = Some("review".into());
        projected.agent_order = vec!["pane_3".into()];
    });
    let frame = state.compose(106, 30).expect("view frame");
    assert_eq!(agent_hit_ids(&state), ["pane_3"]);
    assert_eq!(state.hits.agent_pinned_rows, 1);
    assert!(!frame_text(&frame).contains("no matching agents"));
}

#[test]
fn collapsed_and_mobile_agent_lists_only_reorder_for_pinned_agents() {
    let mut collapsed = pinned_shell(&["agent pane_7"]);
    collapsed.sidebar_collapsed = true;
    collapsed.compose(106, 30).expect("collapsed frame");
    assert_eq!(agent_hit_ids(&collapsed)[..2], ["pane_7", "pane_1"]);
    assert_eq!(collapsed.hits.agent_pinned_rows, 0);

    let mut mobile = pinned_shell_with(&["agent pane_7"], |config, projected| {
        config.ui.agent_panel_sort = crate::config::AgentPanelSortConfig::Priority;
        projected.agents[19].agent_status = AgentStatus::Blocked;
    });
    mobile.compose(44, 80).expect("mobile header");
    let switch = mobile.hits.mobile_switch;
    left_click(&mut mobile, switch.x, switch.y);
    mobile.compose(44, 80).expect("mobile switcher");
    let agents = mobile
        .hits
        .mobile_targets
        .iter()
        .filter_map(|(_, target)| match target {
            ClientMobileTarget::Agent { pane_id, .. } => Some(pane_id.as_str()),
            _ => None,
        })
        .take(2)
        .collect::<Vec<_>>();
    assert_eq!(agents, ["pane_7", "pane_20"]);
}

#[test]
fn muted_agent_sidebar_rows_do_not_stack_terminal_faint() {
    let mut projected = snapshot();
    projected.tabs[0].label = "second".into();
    projected.tabs[0].custom_label = true;
    projected.agents = vec![ClientShellAgent {
        pane_id: "pane_1".into(),
        workspace_id: "ws_1".into(),
        tab_id: "tab_1".into(),
        name: Some("reviewer".into()),
        display_agent: None,
        agent: Some("pi".into()),
        title: None,
        terminal_title: None,
        terminal_title_stripped: None,
        agent_status: AgentStatus::Working,
        state_change_seq: 1,
        state_labels: Vec::new(),
        tokens: Vec::new(),
        focused: true,
    }];
    let mut state = ClientShellState::new(ClientShellConfig::from_config(&Config::default()));
    state.set_snapshot(Box::new(projected));
    state.set_pane_surface(surface());
    let frame = state.compose(106, 30).expect("agent sidebar frame");
    let row = state.hits.agents.first().expect("agent row hit").0;
    let buffer = frame.to_ratatui_buffer().expect("agent sidebar buffer");

    for (label, needle) in [("tab", "second"), ("agent", "reviewer"), ("separator", "·")] {
        let (x, y) = cell_symbol_position(&frame, row, needle);
        let cell = buffer.cell((x, y)).expect("muted sidebar cell");
        assert!(
            !cell.modifier.contains(Modifier::DIM),
            "{label} cell at ({x},{y}) should not stack terminal faint: {cell:?}"
        );
    }
}

#[test]
fn workspace_state_text_does_not_stack_terminal_faint() {
    use crate::config::SpaceSidebarToken;

    let mut config = Config::default();
    config.ui.sidebar.spaces.rows = vec![
        vec![SpaceSidebarToken::StateIcon, SpaceSidebarToken::Workspace],
        vec![SpaceSidebarToken::StateText],
    ];
    let mut state = ClientShellState::new(ClientShellConfig::from_config(&config));
    state.set_snapshot(Box::new(snapshot()));
    state.set_pane_surface(surface());
    let frame = state.compose(106, 30).expect("workspace sidebar frame");
    let rect = state.hits.workspaces.first().expect("workspace hit").rect;
    let buffer = frame.to_ratatui_buffer().expect("workspace sidebar buffer");
    let (x, y) = cell_symbol_position(&frame, rect, "idle");
    let cell = buffer.cell((x, y)).expect("workspace state text cell");
    assert!(
        !cell.modifier.contains(Modifier::DIM),
        "workspace state text at ({x},{y}) should not stack terminal faint: {cell:?}"
    );
}

#[test]
fn active_agent_view_controls_sidebar_order_and_focus_indices() {
    let mut projected = snapshot();
    let mut second_pane = projected.panes[0].clone();
    second_pane.pane_id = "pane_2".into();
    second_pane.focused = false;
    projected.panes.push(second_pane.clone());
    let mut third_pane = second_pane;
    third_pane.pane_id = "pane_3".into();
    projected.panes.push(third_pane);
    projected.agents = vec![
        ClientShellAgent {
            pane_id: "pane_1".into(),
            workspace_id: "ws_1".into(),
            tab_id: "tab_1".into(),
            name: Some("first".into()),
            display_agent: None,
            agent: Some("pi".into()),
            title: None,
            terminal_title: None,
            terminal_title_stripped: None,
            agent_status: AgentStatus::Idle,
            state_change_seq: 1,
            state_labels: Vec::new(),
            tokens: Vec::new(),
            focused: true,
        },
        ClientShellAgent {
            pane_id: "pane_2".into(),
            workspace_id: "ws_1".into(),
            tab_id: "tab_1".into(),
            name: Some("second".into()),
            display_agent: None,
            agent: Some("pi".into()),
            title: None,
            terminal_title: None,
            terminal_title_stripped: None,
            agent_status: AgentStatus::Blocked,
            state_change_seq: 2,
            state_labels: Vec::new(),
            tokens: Vec::new(),
            focused: false,
        },
        ClientShellAgent {
            pane_id: "pane_3".into(),
            workspace_id: "ws_1".into(),
            tab_id: "tab_1".into(),
            name: Some("third".into()),
            display_agent: None,
            agent: Some("pi".into()),
            title: None,
            terminal_title: None,
            terminal_title_stripped: None,
            agent_status: AgentStatus::Idle,
            state_change_seq: 3,
            state_labels: Vec::new(),
            tokens: Vec::new(),
            focused: false,
        },
    ];
    projected.agent_view_label = Some("review".into());
    projected.agent_order = vec!["pane_2".into(), "pane_3".into()];
    let mut state = ClientShellState::new(ClientShellConfig::from_config(&Config::default()));
    state.set_snapshot(Box::new(projected));
    state.set_pane_surface(surface());
    state.compose(106, 30).expect("filtered agent sidebar");
    assert_eq!(
        state
            .hits
            .agents
            .iter()
            .map(|(_, pane_id)| pane_id.as_str())
            .collect::<Vec<_>>(),
        vec!["pane_2", "pane_3"]
    );
    assert_eq!(state.hits.agent_sort_toggle, Rect::default());

    let mut focus = ClientShellInput::default();
    state.record_binding(
        crate::input::KeybindMatch::Action(crate::input::KeybindAction::FocusAgent(0)),
        &mut focus,
    );
    assert!(matches!(
        &focus.actions[..],
        [ClientShellAction::Endpoint { request, .. }]
            if matches!(
                &request.method,
                crate::api::schema::Method::PaneFocus(target) if target.pane_id == "pane_2"
            )
    ));

    let mut next = ClientShellInput::default();
    state.record_binding(
        crate::input::KeybindMatch::Action(crate::input::KeybindAction::NextAgent),
        &mut next,
    );
    assert!(matches!(
        &next.actions[..],
        [ClientShellAction::Endpoint { request, .. }]
            if matches!(
                &request.method,
                crate::api::schema::Method::PaneFocus(target) if target.pane_id == "pane_2"
            )
    ));
}

#[test]
fn agent_sort_toggle_is_client_local_and_persists_per_endpoint() {
    let path = std::env::temp_dir().join(format!(
        "herdr-shell-agent-sort-{}-{}.json",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("clock after epoch")
            .as_nanos()
    ));
    let mut projected = snapshot();
    projected.agents.push(ClientShellAgent {
        pane_id: "pane_1".into(),
        workspace_id: "ws_1".into(),
        tab_id: "tab_1".into(),
        name: Some("pi".into()),
        display_agent: None,
        agent: Some("pi".into()),
        title: None,
        terminal_title: None,
        terminal_title_stripped: None,
        agent_status: AgentStatus::Working,
        state_change_seq: 1,
        state_labels: Vec::new(),
        tokens: Vec::new(),
        focused: true,
    });
    let config =
        ClientShellConfig::from_config(&Config::default()).with_preferences_path(path.clone());
    let mut state = ClientShellState::new(config);
    state.set_snapshot(Box::new(projected));
    state.set_pane_surface(surface());
    state.compose(106, 30).expect("agent sidebar frame");
    let toggle = state.hits.agent_sort_toggle;

    let click = state.handle_raw_events(vec![RawInputEvent::Mouse(crossterm::event::MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: toggle.x,
        row: toggle.y,
        modifiers: KeyModifiers::empty(),
    })]);

    assert_eq!(
        state.config.agent_panel_sort,
        crate::config::AgentPanelSortConfig::Priority
    );
    assert!(click.actions.is_empty());
    let reloaded_config =
        ClientShellConfig::from_config(&Config::default()).with_preferences_path(path.clone());
    let reloaded = ClientShellState::new(reloaded_config);
    assert_eq!(
        reloaded.config.agent_panel_sort,
        crate::config::AgentPanelSortConfig::Priority
    );
    assert!(reloaded.agent_panel_sort_manual);
    std::fs::remove_file(path).expect("remove agent sort preferences");
}

#[test]
fn workspace_actions_preserve_selected_target_and_client_confirmation() {
    let mut snapshot = snapshot();
    let mut second = snapshot.workspaces[0].clone();
    second.workspace_id = "ws_2".into();
    second.number = 2;
    second.label = "second".into();
    second.focused = false;
    snapshot.workspaces.push(second);
    let mut state = ClientShellState::new(ClientShellConfig::from_config(&Config::default()));
    state.set_snapshot(Box::new(snapshot));
    state.mode = ClientShellMode::Navigate;
    state.navigate_workspace_id = state.navigation_target(&ClientEndpointId::Local, "ws_2");

    let rename = state.handle_raw_events(vec![RawInputEvent::Key(crate::input::TerminalKey::new(
        KeyCode::Char('w'),
        KeyModifiers::SHIFT,
    ))]);
    assert!(rename.actions.is_empty());
    assert!(matches!(
        state.overlay.as_ref(),
        Some(ClientShellOverlay::Rename(ClientRenameOverlay {
            target: ClientRenameTarget::Workspace { workspace_id },
            ..
        })) if workspace_id == "ws_2"
    ));
    assert!(state.handle_input_bytes(&[0x15]).actions.is_empty());
    assert!(state.handle_input_bytes(b"renamed").actions.is_empty());
    let save = state.handle_input_bytes(b"\r");
    let [ClientShellAction::Endpoint { request, .. }] = &save.actions[..] else {
        panic!("workspace rename should use endpoint API");
    };
    assert!(matches!(
        &request.method,
        crate::api::schema::Method::WorkspaceRename(params)
            if params.workspace_id == "ws_2" && params.label == "renamed"
    ));

    state.navigate_workspace_id = state.navigation_target(&ClientEndpointId::Local, "ws_2");
    let mut close = ClientShellInput::default();
    state.record_binding(
        crate::input::KeybindMatch::Action(crate::input::KeybindAction::CloseWorkspace),
        &mut close,
    );
    assert!(close.actions.is_empty());
    assert!(matches!(
        state.overlay.as_ref(),
        Some(ClientShellOverlay::ConfirmClose(ClientConfirmCloseOverlay {
            workspace_id,
            ..
        })) if workspace_id == "ws_2"
    ));
    let confirm = state.handle_input_bytes(b"\r");
    let [ClientShellAction::Endpoint { request, .. }] = &confirm.actions[..] else {
        panic!("workspace confirmation should use endpoint API");
    };
    assert!(matches!(
        &request.method,
        crate::api::schema::Method::WorkspaceClose(params)
            if params.workspace_id == "ws_2" && !params.close_group
    ));
}

#[test]
fn desktop_workspace_navigation_reveals_overflowing_selection() {
    let mut projected = snapshot();
    for index in 2..=8 {
        let mut workspace = projected.workspaces[0].clone();
        workspace.workspace_id = format!("ws_{index}");
        workspace.number = index;
        workspace.label = format!("workspace-{index}");
        workspace.focused = false;
        projected.workspaces.push(workspace);
    }
    let mut state = ClientShellState::new(ClientShellConfig::from_config(&Config::default()));
    state.set_snapshot(Box::new(projected));
    state.set_pane_surface(surface());
    state.mode = ClientShellMode::Navigate;
    state.navigate_workspace_id = state.navigation_target(&ClientEndpointId::Local, "ws_1");
    state.compose(106, 12).expect("overflowing sidebar");

    for _ in 0..6 {
        state.handle_input_bytes(b"\x1b[B");
        state.compose(106, 12).expect("revealed workspace");
        let selected = state
            .navigate_workspace_id
            .as_ref()
            .expect("selection")
            .workspace_id
            .as_str();
        assert!(
            state
                .hits
                .workspaces
                .iter()
                .any(|hit| hit.workspace_id == selected),
            "{selected} should remain visible"
        );
    }
}

#[test]
fn named_workspace_overlay_targets_projected_source_workspace() {
    let mut config = Config::default();
    config.ui.prompt_new_workspace_name = true;
    let mut state = ClientShellState::new(ClientShellConfig::from_config(&config));
    state.set_snapshot(Box::new(snapshot()));
    let mut open = ClientShellInput::default();
    state.record_binding(
        crate::input::KeybindMatch::Action(crate::input::KeybindAction::NewWorkspace),
        &mut open,
    );
    assert!(matches!(
        state.overlay.as_ref(),
        Some(ClientShellOverlay::Rename(ClientRenameOverlay {
            input: value,
            target: ClientRenameTarget::NewWorkspace {
                source_workspace_id,
                ..
            },
            ..
        })) if value.as_str() == "repo" && source_workspace_id.as_deref() == Some("ws_1")
    ));
    let create = state.handle_input_bytes(b"\r");
    let [ClientShellAction::Endpoint { request, .. }] = &create.actions[..] else {
        panic!("named workspace should use endpoint API");
    };
    assert!(matches!(
        &request.method,
        crate::api::schema::Method::WorkspaceCreate(params)
            if params.source_workspace_id.as_deref() == Some("ws_1")
                && params.cwd.as_deref() == Some("/repo")
                && params.label.is_none()
    ));
}

#[test]
fn navigate_mode_selects_workspace_locally_then_focuses_by_stable_id() {
    let mut snapshot = snapshot();
    let mut second = snapshot.workspaces[0].clone();
    second.workspace_id = "ws_2".into();
    second.number = 2;
    second.label = "second".into();
    second.focused = false;
    snapshot.workspaces.push(second);
    let mut state = ClientShellState::new(ClientShellConfig::from_config(&Config::default()));
    state.set_snapshot(Box::new(snapshot));
    state.set_pane_surface(surface());

    assert!(state.handle_input_bytes(&[0x02]).actions.is_empty());
    let enter_navigate = state.handle_input_bytes(b"w");
    assert!(enter_navigate.repaint);
    assert_eq!(state.mode, ClientShellMode::Navigate);
    assert_eq!(
        state.navigate_workspace_id,
        state.navigation_target(&ClientEndpointId::Local, "ws_1")
    );

    let invalid = state.handle_input_bytes(b"9");
    assert!(invalid.actions.is_empty());
    assert_eq!(state.mode, ClientShellMode::Navigate);
    assert_eq!(
        state.navigate_workspace_id,
        state.navigation_target(&ClientEndpointId::Local, "ws_1")
    );

    let move_selection = state.handle_input_bytes(b"\x1b[B");
    assert!(move_selection.actions.is_empty());
    assert_eq!(
        state.navigate_workspace_id,
        state.navigation_target(&ClientEndpointId::Local, "ws_2")
    );
    let frame = state.compose(106, 20).expect("navigate frame");
    let text = frame
        .cells
        .chunks(frame.width as usize)
        .map(|row| {
            row.iter()
                .map(|cell| cell.symbol.as_str())
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("\n");
    assert!(text.contains("second"));
    assert!(text.contains("NAVIGATE"));

    let focus = state.handle_input_bytes(b"\r");
    let [ClientShellAction::Endpoint { request, .. }] = &focus.actions[..] else {
        panic!("selected workspace should use endpoint API");
    };
    assert!(matches!(
        &request.method,
        crate::api::schema::Method::WorkspaceFocus(target)
            if target.workspace_id == "ws_2"
    ));
    assert_eq!(state.mode, ClientShellMode::Terminal);
}

#[test]
fn worktree_create_previews_the_endpoint_owned_checkout_path() {
    let mut state = ClientShellState::new(ClientShellConfig::from_config(&Config::default()));
    state.set_snapshot(Box::new(snapshot()));
    state.set_pane_surface(surface());
    let mut prepare = ClientShellInput::default();
    state.record_binding(
        crate::input::KeybindMatch::Action(crate::input::KeybindAction::NewWorktree),
        &mut prepare,
    );
    let [ClientShellAction::Endpoint { request, .. }] = &prepare.actions[..] else {
        panic!("new worktree should prepare through worktree.list");
    };
    assert!(matches!(
        &request.method,
        crate::api::schema::Method::WorktreeList(params)
            if params.workspace_id.as_deref() == Some("ws_1")
    ));
    let request_id = request.id.clone();
    assert!(
        state
            .handle_endpoint_result("boot-1", &request_id, Ok(worktree_list_result(None)))
            .0
    );
    let frame = state.compose(106, 30).expect("new worktree modal");
    let text = frame
        .cells
        .chunks(frame.width as usize)
        .map(|row| {
            row.iter()
                .map(|cell| cell.symbol.as_str())
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("\n");
    assert!(text.contains("new worktree"));
    assert!(text.contains("create and open"));
    assert!(frame.cursor.as_ref().is_some_and(|cursor| cursor.visible));

    assert!(state
        .handle_input_bytes(b"feature/client-shell")
        .actions
        .is_empty());
    assert!(matches!(
        &state.overlay,
        Some(ClientShellOverlay::WorktreeCreate(create))
            if create.checkout_path
                == "/tmp/herdr-worktrees/repo/feature-client-shell"
    ));
    let submit = state.handle_input_bytes(b"\r");
    let [ClientShellAction::Endpoint { request, .. }] = &submit.actions[..] else {
        panic!("worktree create should use endpoint API");
    };
    assert!(matches!(
        &request.method,
        crate::api::schema::Method::WorktreeCreate(params)
            if params.workspace_id.as_deref() == Some("ws_1")
                && params.branch.as_deref() == Some("feature/client-shell")
                && params.path.is_none()
                && !params.focus
    ));
}

#[test]
fn unavailable_worktree_create_does_not_wedge_the_overlay() {
    let mut state = ClientShellState::new(ClientShellConfig::from_config(&Config::default()));
    state.set_snapshot(Box::new(snapshot()));
    state.set_pane_surface(surface());
    let mut prepare = ClientShellInput::default();
    state.record_binding(
        crate::input::KeybindMatch::Action(crate::input::KeybindAction::NewWorktree),
        &mut prepare,
    );
    let [ClientShellAction::Endpoint { request, .. }] = &prepare.actions[..] else {
        panic!("new worktree should prepare through worktree.list");
    };
    state.handle_endpoint_result("boot-1", &request.id, Ok(worktree_list_result(None)));
    state.set_endpoint_methods(Some(vec!["worktree.list".into()]));
    state.handle_input_bytes(b"feature/unavailable");

    let submit = state.handle_input_bytes(b"\r");

    assert!(submit.actions.is_empty());
    assert!(matches!(
        &state.overlay,
        Some(ClientShellOverlay::WorktreeCreate(create)) if !create.creating
    ));
    assert!(state
        .visible_endpoint_notice
        .as_ref()
        .is_some_and(|notice| notice.key.code == "worktree.create"));
}

#[test]
fn worktree_action_errors_expire_without_more_input() {
    let mut state = ClientShellState::new(ClientShellConfig::from_config(&Config::default()));
    state.set_snapshot(Box::new(snapshot()));
    state.set_pane_surface(surface());

    let mut guard = ClientShellInput::default();
    state.record_binding(
        crate::input::KeybindMatch::Action(crate::input::KeybindAction::RemoveWorktree),
        &mut guard,
    );
    let message = "This workspace is not a Herdr-managed worktree checkout.";
    assert_eq!(state.endpoint_error.as_deref(), Some(message));

    let deadline = state.endpoint_error_deadline.expect("deadline");
    assert!(!state.tick_endpoint_error(deadline - std::time::Duration::from_secs(1)));
    assert_eq!(state.endpoint_error.as_deref(), Some(message));

    assert!(state.tick_endpoint_error(deadline + std::time::Duration::from_millis(1)));
    assert!(state.endpoint_error.is_none());

    // A repeated identical message must start a fresh lifetime instead of
    // inheriting the earlier deadline.
    let before_repeat = std::time::Instant::now();
    state.set_endpoint_error(message);
    assert!(
        state.endpoint_error_deadline.expect("deadline")
            >= before_repeat + std::time::Duration::from_secs(5)
    );
}

#[test]
fn worktree_prepare_rejection_notice_expires() {
    let mut state = ClientShellState::new(ClientShellConfig::from_config(&Config::default()));
    state.set_snapshot(Box::new(snapshot()));
    state.set_pane_surface(surface());
    let mut prepare = ClientShellInput::default();
    state.record_binding(
        crate::input::KeybindMatch::Action(crate::input::KeybindAction::NewWorktree),
        &mut prepare,
    );
    let [ClientShellAction::Endpoint { request, .. }] = &prepare.actions[..] else {
        panic!("new worktree should prepare through worktree.list");
    };
    let request_id = request.id.clone();
    state.handle_endpoint_result(
        "boot-1",
        &request_id,
        Err(ClientShellEndpointError {
            code: Some("not_git_worktree".into()),
            message: "Herdr worktree actions require a workspace inside a Git work tree".into(),
        }),
    );
    let notice = state
        .visible_endpoint_notice
        .as_ref()
        .expect("rejection notice");
    assert!(notice.key.code.contains("not_git_worktree"));
    let deadline = notice.deadline;

    let (_, repaint) = state.tick_notifications(deadline + std::time::Duration::from_millis(1));
    assert!(repaint);
    assert!(state.visible_endpoint_notice.is_none());
}

#[test]
fn worktree_open_filters_and_clicks_a_stable_public_entry() {
    let mut state = ClientShellState::new(ClientShellConfig::from_config(&Config::default()));
    state.set_snapshot(Box::new(snapshot()));
    state.set_pane_surface(surface());
    let mut prepare = ClientShellInput::default();
    state.record_binding(
        crate::input::KeybindMatch::Action(crate::input::KeybindAction::OpenWorktree),
        &mut prepare,
    );
    let [ClientShellAction::Endpoint { request, .. }] = &prepare.actions[..] else {
        panic!("open worktree should prepare through worktree.list");
    };
    let request_id = request.id.clone();
    state.handle_endpoint_result("boot-1", &request_id, Ok(worktree_list_result(None)));
    let frame = state.compose(106, 30).expect("open worktree modal");
    let text = frame
        .cells
        .chunks(frame.width as usize)
        .map(|row| {
            row.iter()
                .map(|cell| cell.symbol.as_str())
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("\n");
    assert!(text.contains("feature"));
    let row = state.hits.worktree_rows[0].0;
    let open = state.handle_raw_events(vec![RawInputEvent::Mouse(crossterm::event::MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: row.x + 2,
        row: row.y,
        modifiers: KeyModifiers::empty(),
    })]);
    let [ClientShellAction::Endpoint { request, .. }] = &open.actions[..] else {
        panic!("worktree row should open through endpoint API");
    };
    assert!(matches!(
        &request.method,
        crate::api::schema::Method::WorktreeOpen(params)
            if params.workspace_id.as_deref() == Some("ws_1")
                && params.path.as_deref() == Some("/repo-feature")
                && params.focus
    ));
}

#[test]
fn worktree_remove_escalates_recoverable_failure_to_force_confirmation() {
    for (code, message, expect_force) in [
        ("dirty_worktree_requires_force", "dirty worktree", true),
        (
            "worktree_remove_failed",
            "fatal: '/repo-feature' is not a working tree",
            true,
        ),
        ("worktree_remove_failed", "Permission denied", false),
        ("server_unavailable", "is not a working tree", false),
    ] {
        let mut snapshot = snapshot();
        snapshot.workspaces[0].worktree = Some(ClientShellWorktree {
            key: "repo-key".into(),
            label: "repo".into(),
            is_linked_worktree: true,
        });
        let mut state = ClientShellState::new(ClientShellConfig::from_config(&Config::default()));
        state.set_snapshot(Box::new(snapshot));
        state.set_pane_surface(surface());
        let mut prepare = ClientShellInput::default();
        state.record_binding(
            crate::input::KeybindMatch::Action(crate::input::KeybindAction::RemoveWorktree),
            &mut prepare,
        );
        let [ClientShellAction::Endpoint { request, .. }] = &prepare.actions[..] else {
            panic!("remove worktree should prepare through worktree.list");
        };
        let request_id = request.id.clone();
        state.handle_endpoint_result(
            "boot-1",
            &request_id,
            Ok(worktree_list_result(Some("ws_1"))),
        );
        let remove = state.handle_input_bytes(b"\r");
        let [ClientShellAction::Endpoint { request, .. }] = &remove.actions[..] else {
            panic!("worktree remove should use endpoint API");
        };
        assert!(matches!(
            &request.method,
            crate::api::schema::Method::WorktreeRemove(params)
                if params.workspace_id == "ws_1" && !params.force
        ));
        let request_id = request.id.clone();
        let (_, actions) = state.handle_endpoint_result(
            "boot-1",
            &request_id,
            Err(ClientShellEndpointError {
                code: Some(code.into()),
                message: message.into(),
            }),
        );
        assert!(actions.is_empty(), "failure must not retry automatically");
        let Some(ClientShellOverlay::WorktreeRemove(remove)) = &state.overlay else {
            panic!("failed remove should keep its confirmation");
        };
        assert!(!remove.removing);
        assert_eq!(remove.force_confirmation, expect_force);
        if !expect_force {
            assert_eq!(remove.error.as_deref(), Some(message));
            continue;
        }
        assert!(remove.error.is_none());
        let frame = state.compose(106, 30).expect("force remove modal");
        let text = frame
            .cells
            .chunks(frame.width as usize)
            .map(|row| {
                row.iter()
                    .map(|cell| cell.symbol.as_str())
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n");
        assert!(text.contains("delete anyway"));
        assert!(text.contains("permanently deleted"));
        let force = state.handle_input_bytes(b"\r");
        let [ClientShellAction::Endpoint { request, .. }] = &force.actions[..] else {
            panic!("forced worktree remove should use endpoint API");
        };
        assert!(matches!(
            &request.method,
            crate::api::schema::Method::WorktreeRemove(params)
                if params.workspace_id == "ws_1" && params.force
        ));
        let request_id = request.id.clone();
        let (_, actions) = state.handle_endpoint_result(
            "boot-1",
            &request_id,
            Err(ClientShellEndpointError {
                code: Some("worktree_remove_failed".into()),
                message: "fatal: '/repo-feature' is not a working tree".into(),
            }),
        );
        assert!(actions.is_empty());
        let Some(ClientShellOverlay::WorktreeRemove(remove)) = &state.overlay else {
            panic!("forced failure should keep its confirmation");
        };
        assert!(!remove.removing);
        assert_eq!(
            remove.error.as_deref(),
            Some("fatal: '/repo-feature' is not a working tree")
        );
        state.handle_input_bytes(b"\x1b");
        assert!(state.overlay.is_none());
    }
}

#[test]
fn semantic_notifications_use_client_policy_and_stable_navigation_targets() {
    let mut config = ClientShellConfig::from_config(&Config::default());
    config.toast_delivery = crate::config::ToastDelivery::Herdr;
    config.toast_delay_seconds = 0;
    let mut state = ClientShellState::new(config);
    let mut projected = snapshot();
    projected.agents.push(ClientShellAgent {
        pane_id: "pane_2".into(),
        workspace_id: "ws_2".into(),
        tab_id: "tab_2".into(),
        name: None,
        display_agent: Some("codex".into()),
        agent: Some("codex".into()),
        title: None,
        terminal_title: None,
        terminal_title_stripped: None,
        agent_status: AgentStatus::Blocked,
        state_change_seq: 1,
        state_labels: Vec::new(),
        tokens: Vec::new(),
        focused: false,
    });
    state.set_snapshot(Box::new(projected));
    state.set_pane_surface(surface());
    let now = std::time::Instant::now();
    let (effects, repaint) = state.receive_notification(
        &ClientEndpointId::Local,
        SemanticNotification {
            kind: SemanticNotificationKind::NeedsAttention,
            title: "codex needs attention".into(),
            body: Some("other · 2".into()),
            sound: Some(SemanticNotificationSound::Request),
            agent: Some("codex".into()),
            workspace_id: Some("ws_2".into()),
            tab_id: Some("tab_2".into()),
            pane_id: Some("pane_2".into()),
            position: None,
        },
        now,
    );
    assert!(repaint);
    assert!(matches!(
        effects.as_slice(),
        [ClientShellNotificationEffect::Sound {
            sound: crate::sound::Sound::Request,
            ..
        }]
    ));
    let frame = state.compose(100, 28).expect("notification frame");
    let rendered = frame
        .cells
        .chunks(frame.width as usize)
        .map(|row| {
            row.iter()
                .map(|cell| cell.symbol.as_str())
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("\n");
    assert!(rendered.contains("codex needs attention"));
    let hit = state.hits.notification_toast;
    let click = || {
        RawInputEvent::Mouse(crossterm::event::MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: hit.x,
            row: hit.y,
            modifiers: KeyModifiers::empty(),
        })
    };
    state.mode = ClientShellMode::Navigate;
    let ignored = state.handle_raw_events(vec![click()]);
    assert!(ignored.actions.is_empty());
    assert!(state.visible_notification.is_some());

    state.mode = ClientShellMode::Terminal;
    let outcome = state.handle_raw_events(vec![click()]);
    assert!(outcome.actions.iter().any(|action| matches!(
        action,
        ClientShellAction::Endpoint { request, .. }
            if matches!(
                &request.method,
                crate::api::schema::Method::PaneFocus(params)
                    if params.pane_id == "pane_2"
            )
    )));
    assert!(state.visible_notification.is_none());

    state.receive_notification(
        &ClientEndpointId::Local,
        SemanticNotification {
            kind: SemanticNotificationKind::NeedsAttention,
            title: "codex needs attention".into(),
            body: None,
            sound: None,
            agent: Some("codex".into()),
            workspace_id: Some("ws_2".into()),
            tab_id: Some("tab_2".into()),
            pane_id: Some("pane_2".into()),
            position: None,
        },
        now,
    );
    let mut keybind = ClientShellInput::default();
    state.record_binding(
        crate::input::KeybindMatch::Action(crate::input::KeybindAction::OpenNotificationTarget),
        &mut keybind,
    );
    assert!(keybind.actions.iter().any(|action| matches!(
        action,
        ClientShellAction::Endpoint { request, .. }
            if matches!(
                &request.method,
                crate::api::schema::Method::PaneFocus(params)
                    if params.pane_id == "pane_2"
            )
    )));
    assert!(state.visible_notification.is_none());

    state.receive_notification(
        &ClientEndpointId::Local,
        SemanticNotification {
            kind: SemanticNotificationKind::NeedsAttention,
            title: "first".into(),
            body: None,
            sound: None,
            agent: Some("codex".into()),
            workspace_id: Some("ws_2".into()),
            tab_id: Some("tab_2".into()),
            pane_id: Some("pane_2".into()),
            position: None,
        },
        now,
    );
    assert!(state.visible_notification.is_some());
    state.config.toast_delay_seconds = 1;
    let (_, repaint) = state.receive_notification(
        &ClientEndpointId::Local,
        SemanticNotification {
            kind: SemanticNotificationKind::NeedsAttention,
            title: "replacement".into(),
            body: None,
            sound: None,
            agent: Some("codex".into()),
            workspace_id: Some("ws_2".into()),
            tab_id: Some("tab_2".into()),
            pane_id: Some("pane_2".into()),
            position: None,
        },
        now,
    );
    assert!(repaint);
    assert!(state.visible_notification.is_none());
    assert_eq!(state.pending_notifications.len(), 1);
}

#[test]
fn clicking_detail_rows_folds_workspace_and_space_key_unfolds() {
    use crossterm::event::{KeyCode, KeyModifiers, MouseButton, MouseEventKind};
    let mut config = ClientShellConfig::from_config(&Config::default());
    config.spaces.rows = vec![
        vec![crate::config::SpaceSidebarToken::Workspace],
        vec![crate::config::SpaceSidebarToken::Worktree],
        vec![crate::config::SpaceSidebarToken::Branch],
    ];
    let mut state = ClientShellState::new(config);
    let mut snapshot = snapshot();
    snapshot.workspaces[0].label = "prompts-box".into();
    snapshot.workspaces[0].branch = Some("chore/x".into());
    snapshot.workspaces[0].worktree_name = Some("wt-fold".into());
    state.set_snapshot(Box::new(snapshot));
    state.set_pane_surface(surface());
    let frame = state.compose(106, 20).expect("composed frame");
    let text = frame_text(&frame);
    assert!(text.contains("wt-fold"));
    assert!(text.contains("chore/x"));
    let hit_rect = state.hits.workspaces[0].rect;
    assert_eq!(hit_rect.height, 3);
    let detail = state.hits.workspaces[0]
        .detail_rect
        .expect("detail rows are a click target");

    let click = |column: u16, row: u16| {
        RawInputEvent::Mouse(MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column,
            row,
            modifiers: KeyModifiers::empty(),
        })
    };
    let outcome = state.handle_raw_events(vec![click(detail.x + 1, detail.y)]);
    assert!(
        outcome.actions.is_empty(),
        "folding must not focus the workspace"
    );
    assert!(state.folded_workspaces.contains("ws_1"));
    let folded = state.compose(106, 20).expect("folded frame");
    let text = frame_text(&folded);
    assert!(!text.contains("wt-fold"));
    assert!(!text.contains("chore/x"));
    assert!(text.contains("\u{2026}"));
    assert_eq!(state.hits.workspaces[0].rect.height, 1);
    let unfold = state.hits.workspaces[0]
        .fold_toggle
        .expect("fold glyph is a click target");
    state.handle_raw_events(vec![click(unfold.x, unfold.y)]);
    assert!(!state.folded_workspaces.contains("ws_1"));

    state.mode = ClientShellMode::Navigate;
    state.navigate_workspace_id = state.navigation_target(&ClientEndpointId::Local, "ws_1");
    state.handle_raw_events(vec![RawInputEvent::Key(crate::input::TerminalKey::new(
        KeyCode::Char(' '),
        KeyModifiers::empty(),
    ))]);
    assert!(state.folded_workspaces.contains("ws_1"));
    assert_eq!(
        state.mode,
        ClientShellMode::Navigate,
        "space keeps navigate mode"
    );
    state.handle_raw_events(vec![RawInputEvent::Key(crate::input::TerminalKey::new(
        KeyCode::Char(' '),
        KeyModifiers::empty(),
    ))]);
    assert!(!state.folded_workspaces.contains("ws_1"));
}

#[test]
fn auto_named_worktree_branch_is_hidden_but_custom_branch_shows() {
    let mut config = ClientShellConfig::from_config(&Config::default());
    config.spaces.rows = vec![
        vec![crate::config::SpaceSidebarToken::Workspace],
        vec![crate::config::SpaceSidebarToken::Worktree],
        vec![crate::config::SpaceSidebarToken::Branch],
    ];
    let mut state = ClientShellState::new(config);
    let mut snapshot = snapshot();
    snapshot.workspaces[0].label = "dotfiles".into();
    snapshot.workspaces[0].worktree_name = Some("wt-fold".into());
    snapshot.workspaces[0].branch = Some("worktree-wt-fold".into());
    state.set_snapshot(Box::new(snapshot));
    state.set_pane_surface(surface());
    let frame = state.compose(106, 20).expect("composed frame");
    let text = frame_text(&frame);
    assert!(text.contains("wt:wt-fold"));
    assert!(!text.contains("worktree-wt-fold"));
    assert_eq!(state.hits.workspaces[0].rect.height, 2);

    let mut replacement = (**state.snapshot.as_ref().expect("snapshot")).clone();
    replacement.revision = 2;
    replacement.workspaces[0].branch = Some("feat/real-work".into());
    let mut replacement_surface = surface();
    replacement_surface.projection_revision = 2;
    state.set_snapshot(Box::new(replacement));
    state.set_pane_surface(replacement_surface);
    let frame = state.compose(106, 20).expect("composed frame");
    let text = frame_text(&frame);
    assert!(text.contains("feat/real-work"));
    assert_eq!(state.hits.workspaces[0].rect.height, 3);
}

#[test]
fn space_lists_each_worktree_in_the_active_split_tab_once() {
    let mut config = ClientShellConfig::from_config(&Config::default());
    config.spaces.rows = vec![
        vec![crate::config::SpaceSidebarToken::Workspace],
        vec![crate::config::SpaceSidebarToken::Worktree],
        vec![crate::config::SpaceSidebarToken::Branch],
    ];
    let mut state = ClientShellState::new(config);
    let mut snapshot = snapshot();
    snapshot.workspaces[0].label = "auto-teikeikun".into();
    snapshot.workspaces[0].worktree_name = Some("first-checkout".into());
    snapshot.workspaces[0].branch = Some("claude/p1-7-remove-basic-auth".into());
    snapshot.panes[0].git_context = Some(crate::protocol::ClientShellPaneGitContext {
        repo_key: "/auto-teikeikun/.git".into(),
        repo: "auto-teikeikun".into(),
        worktree: Some("first-checkout".into()),
    });
    let mut second = snapshot.panes[0].clone();
    second.pane_id = "pane_2".into();
    second.git_context.as_mut().unwrap().worktree = Some("second-checkout".into());
    snapshot.panes.push(second.clone());
    second.pane_id = "pane_3".into();
    snapshot.panes.push(second);
    let mut other_tab = snapshot.panes[0].clone();
    other_tab.pane_id = "pane_4".into();
    other_tab.tab_id = "other_tab".into();
    other_tab.git_context.as_mut().unwrap().worktree = Some("not-active".into());
    snapshot.panes.push(other_tab);
    state.set_snapshot(Box::new(snapshot));
    state.set_pane_surface(surface());

    let frame = state.compose(106, 20).expect("composed frame");
    let text = frame_text(&frame);
    assert!(text.contains("wt:first-checkout"));
    assert_eq!(text.matches("wt:second-checkout").count(), 1);
    assert!(!text.contains("not-active"));
    assert!(text.find("wt:first-checkout").unwrap() < text.find("claude/p1-7").unwrap());
    assert!(text.find("claude/p1-7").unwrap() < text.find("wt:second-checkout").unwrap());
    assert_eq!(state.hits.workspaces[0].rect.height, 4);
}

#[test]
fn space_shows_a_secondary_worktree_when_the_root_pane_is_on_main() {
    let mut config = ClientShellConfig::from_config(&Config::default());
    config.spaces.rows = vec![
        vec![crate::config::SpaceSidebarToken::Workspace],
        vec![crate::config::SpaceSidebarToken::Worktree],
    ];
    let mut state = ClientShellState::new(config);
    let mut snapshot = snapshot();
    snapshot.panes[0].git_context = Some(crate::protocol::ClientShellPaneGitContext {
        repo_key: "/client-shell/.git".into(),
        repo: "client-shell".into(),
        worktree: None,
    });
    let mut second = snapshot.panes[0].clone();
    second.pane_id = "pane_2".into();
    second.git_context.as_mut().unwrap().worktree = Some("linked-checkout".into());
    snapshot.panes.push(second);
    state.set_snapshot(Box::new(snapshot));
    state.set_pane_surface(surface());

    let frame = state.compose(106, 20).expect("composed frame");
    assert!(frame_text(&frame).contains("wt:linked-checkout"));
    assert_eq!(state.hits.workspaces[0].rect.height, 2);
}

#[test]
fn mixed_project_split_space_groups_worktrees_under_each_project() {
    let mut config = ClientShellConfig::from_config(&Config::default());
    config.spaces.rows = vec![
        vec![crate::config::SpaceSidebarToken::Workspace],
        vec![crate::config::SpaceSidebarToken::Worktree],
        vec![crate::config::SpaceSidebarToken::Branch],
    ];
    let mut state = ClientShellState::new(config);
    let mut snapshot = snapshot();
    snapshot.workspaces[0].label = "prompts-box".into();
    snapshot.workspaces[0].worktree_name = Some("splendid".into());
    snapshot.panes[0].git_context = Some(crate::protocol::ClientShellPaneGitContext {
        repo_key: "/prompts-box/.git".into(),
        repo: "prompts-box".into(),
        worktree: Some("splendid".into()),
    });
    let mut second = snapshot.panes[0].clone();
    second.pane_id = "pane_2".into();
    second.git_context = Some(crate::protocol::ClientShellPaneGitContext {
        repo_key: "/character-message-scheduler/.git".into(),
        repo: "character-message-scheduler".into(),
        worktree: Some("replicated".into()),
    });
    snapshot.panes.push(second);
    state.set_snapshot(Box::new(snapshot));
    state.set_pane_surface(surface());

    let frame = state.compose(106, 20).expect("composed frame");
    let text = frame_text(&frame);
    assert!(text.contains("2 projects"));
    assert!(text.contains("prompts-box"));
    assert!(text.contains("wt:splendid"));
    assert!(text.contains("character-message"));
    assert!(text.contains("wt:replicated"));
    assert!(text.find("prompts-box").unwrap() < text.find("wt:splendid").unwrap());
    assert!(text.find("wt:splendid").unwrap() < text.find("character-message").unwrap());
    assert!(text.find("character-message").unwrap() < text.find("wt:replicated").unwrap());
    assert_eq!(state.hits.workspaces[0].rect.height, 5);
}

#[test]
fn spaces_keep_same_named_repositories_separate() {
    let mut config = ClientShellConfig::from_config(&Config::default());
    config.spaces.rows = vec![
        vec![crate::config::SpaceSidebarToken::Workspace],
        vec![crate::config::SpaceSidebarToken::Worktree],
    ];
    let mut state = ClientShellState::new(config);
    let mut snapshot = snapshot();
    snapshot.workspaces[0].label = "api".into();
    snapshot.workspaces[0].worktree_name = Some("feature".into());
    snapshot.panes[0].git_context = Some(crate::protocol::ClientShellPaneGitContext {
        repo_key: "/a/api/.git".into(),
        repo: "api".into(),
        worktree: Some("feature".into()),
    });
    let mut second = snapshot.panes[0].clone();
    second.pane_id = "pane_2".into();
    second.git_context.as_mut().unwrap().repo_key = "/b/api/.git".into();
    snapshot.panes.push(second);
    state.set_snapshot(Box::new(snapshot));
    state.set_pane_surface(surface());

    let frame = state.compose(106, 20).expect("composed frame");
    let text = frame_text(&frame);
    assert!(text.contains("2 projects"));
    assert!(text.contains("api (1)"));
    assert!(text.contains("api (2)"));
    assert_eq!(text.matches("wt:feature").count(), 2);
}

fn frame_text(frame: &crate::protocol::FrameData) -> String {
    frame
        .cells
        .chunks(frame.width as usize)
        .map(|row| {
            row.iter()
                .map(|cell| cell.symbol.as_str())
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Footer rows `title`, a blank spacer, then `x reset`: the band reads `quota │ X1 2d2h`.
fn bottom_footer_shell(action: Option<&str>) -> ClientShellState {
    footer_shell_with(|config| {
        let custom = |name: &str| crate::config::AgentSidebarToken::Custom(name.into());
        let agents = &mut config.ui.sidebar.agents;
        agents.footer = vec![
            vec![custom("title")],
            vec![custom("gap")],
            vec![custom("x"), custom("reset")],
        ];
        agents.footer_position = crate::config::AgentFooterPositionConfig::Bottom;
        agents.footer_plugin_action = action.map(str::to_owned);
    })
}

#[test]
fn bottom_footer_draws_one_line_band_and_leaves_the_agent_panel_alone() {
    let mut state = bottom_footer_shell(None);
    let frame = state.compose(106, 30).expect("band frame");
    let bar = state.layout(106, 30).footer_bar;
    assert_eq!((bar.y, bar.bottom(), bar.right()), (29, 30, 106));

    assert_eq!(
        sidebar_line(&frame, bar, bar.y),
        "quota │ X1 2d2h",
        "rows join with a divider and the U+2800 spacer row is skipped"
    );
    let sidebar = state.layout(106, 30).sidebar;
    assert!(
        (0..30).all(|y| !sidebar_line(&frame, sidebar, y).contains("quota")),
        "the Agent panel draws no footer"
    );
    assert_eq!(
        state.hits.agent_body.bottom(),
        state.hits.sidebar_toggle.bottom(),
        "the list takes back the footer rows"
    );

    state.sidebar_collapsed = true;
    let collapsed = state.compose(106, 30).expect("collapsed frame");
    let bar = state.layout(106, 30).footer_bar;
    assert!(bar.x > 0);
    assert_eq!(sidebar_line(&collapsed, bar, bar.y), "quota │ X1 2d2h");
}

#[test]
fn bottom_footer_click_runs_the_plugin_action_and_flashes_the_band() {
    let mut state = bottom_footer_shell(Some("herdr-agent-quota.refresh"));
    state.compose(106, 30).expect("band frame");
    let bar = state.layout(106, 30).footer_bar;
    assert_eq!(state.hits.agent_footer, bar);

    let click = left_click(&mut state, bar.x + 1, bar.y);
    let [ClientShellAction::Endpoint { request, .. }] = &click.actions[..] else {
        panic!("expected one endpoint request, got {:?}", click.actions);
    };
    let crate::api::schema::Method::PluginActionInvoke(params) = &request.method else {
        panic!("expected plugin.action.invoke");
    };
    assert_eq!(params.action_id, "herdr-agent-quota.refresh");

    let flashing = state.compose(106, 30).expect("flash frame");
    assert!((bar.x..bar.right()).all(|x| {
        flashing.cells[bar.y as usize * flashing.width as usize + x as usize].modifier
            & Modifier::REVERSED.bits()
            != 0
    }));

    let mut inert = bottom_footer_shell(None);
    inert.compose(106, 30).expect("band frame");
    assert_eq!(inert.hits.agent_footer, Rect::default());
}

#[test]
fn bottom_footer_band_survives_a_frame_without_a_pane_surface() {
    let mut state = bottom_footer_shell(Some("herdr-agent-quota.refresh"));
    state.pane_surface = None;
    let frame = state.compose(106, 30).expect("unavailable frame");
    let bar = state.layout(106, 30).footer_bar;
    assert_eq!(sidebar_line(&frame, bar, bar.y), "quota │ X1 2d2h");
    assert_eq!(state.hits.agent_footer, bar);

    // A mode bar uses the row above the band instead of covering it.
    state.mode = ClientShellMode::Resize;
    let frame = state.compose(106, 30).expect("unavailable resize frame");
    assert_eq!(sidebar_line(&frame, bar, bar.y), "quota │ X1 2d2h");
    assert!(sidebar_line(&frame, Rect::new(0, 0, 106, 30), bar.y - 1).contains("RESIZE"));

    // No snapshot, no band.
    let mut empty = ClientShellState::new(ClientShellConfig::from_config(&Config::default()));
    empty.config.agents.footer_position = crate::config::AgentFooterPositionConfig::Bottom;
    empty.config.agents.footer = vec![vec![crate::config::AgentSidebarToken::Custom("x".into())]];
    let frame = empty.compose(106, 30).expect("empty frame");
    assert_eq!(
        sidebar_line(&frame, empty.layout(106, 30).footer_bar, 29),
        ""
    );
}

#[test]
fn bottom_footer_gap_rows_are_blank_default_style_and_not_clickable() {
    let assert_blank = |frame: &FrameData, gap: Rect| {
        assert_eq!(gap.height, 1);
        let plain = crate::protocol::CellData::from_ratatui_cell(&ratatui::buffer::Cell::default());
        for x in gap.x..gap.right() {
            let cell = &frame.cells[gap.y as usize * frame.width as usize + x as usize];
            assert_eq!(cell.symbol, " ");
            assert_eq!(
                (cell.fg, cell.bg, cell.modifier),
                (plain.fg, plain.bg, 0),
                "gap cell at x={x} must carry no colors"
            );
        }
    };
    let mut state = bottom_footer_shell(Some("herdr-agent-quota.refresh"));
    state.config.agents.footer_bar_gap = 1;
    let frame = state.compose(106, 30).expect("band frame");
    let layout = state.layout(106, 30);
    assert_eq!(layout.footer_gap.bottom(), layout.footer_bar.y);
    assert_blank(&frame, layout.footer_gap);
    assert_eq!(
        sidebar_line(&frame, layout.footer_bar, layout.footer_bar.y),
        "quota │ X1 2d2h"
    );
    assert_eq!(state.hits.agent_footer, layout.footer_bar);
    let click = left_click(&mut state, layout.footer_gap.x + 1, layout.footer_gap.y);
    assert!(
        !click
            .actions
            .iter()
            .any(|a| matches!(a, ClientShellAction::Endpoint { .. })),
        "the gap runs no footer action: {:?}",
        click.actions
    );

    state.pane_surface = None;
    let frame = state.compose(106, 30).expect("unavailable frame");
    assert_blank(&frame, layout.footer_gap);
    assert_eq!(state.hits.agent_footer, layout.footer_bar);
}

/// Two spaces: `client-shell` (a titled head card and a plain card) and `other`.
/// Unfolded cards add an `agent <pane>` line; folded cards keep the title and state.
fn fold_snapshot() -> ClientShellSnapshot {
    let mut projected = snapshot();
    let mut second = projected.workspaces[0].clone();
    second.workspace_id = "ws_2".into();
    second.label = "other".into();
    second.number = 2;
    second.focused = false;
    projected.workspaces.push(second);
    let agent = |pane: &str, workspace: &str, status, seq, tokens: &[(&str, &str)]| {
        let mut agent = footer_agent(pane, status, seq, tokens);
        agent.workspace_id = workspace.into();
        agent
    };
    projected.agents = vec![
        agent(
            "pane_1",
            "ws_1",
            AgentStatus::Idle,
            1,
            &[("title", "client-shell")],
        ),
        agent("pane_2", "ws_1", AgentStatus::Working, 2, &[]),
        agent(
            "pane_3",
            "ws_2",
            AgentStatus::Idle,
            3,
            &[("title", "other")],
        ),
    ];
    projected
}

fn fold_config(configure: impl FnOnce(&mut crate::config::AgentsSidebarConfig)) -> Config {
    use crate::config::AgentSidebarToken::{Agent, Custom, StateIcon, StateText};
    let mut config = Config::default();
    let agents = &mut config.ui.sidebar.agents;
    // rows_by_agent must lose to folded_rows while folded.
    agents.rows_by_agent.insert(
        "pi".into(),
        vec![
            vec![Custom("title".into())],
            vec![StateIcon, StateText],
            vec![Agent],
        ],
    );
    agents.folded_rows = vec![vec![Custom("title".into())], vec![StateText]];
    agents.fold_toggle_token = Some("$title".into());
    configure(agents);
    config
}

fn fold_shell_from(config: &Config, path: Option<std::path::PathBuf>) -> ClientShellState {
    let mut shell_config = ClientShellConfig::from_config(config);
    if let Some(path) = path {
        shell_config = shell_config.with_preferences_path(path);
    }
    let mut state = ClientShellState::new(shell_config);
    state.set_snapshot(Box::new(fold_snapshot()));
    state.set_pane_surface(surface());
    state
}

fn fold_shell(configure: impl FnOnce(&mut crate::config::AgentsSidebarConfig)) -> ClientShellState {
    fold_shell_from(&fold_config(configure), None)
}

fn fold_state_of(state: &ClientShellState, workspace_id: &str) -> Option<bool> {
    state
        .hits
        .agent_fold_toggles
        .iter()
        .find(|(_, _, id, _)| id == workspace_id)
        .map(|(_, _, _, folded)| *folded)
}

#[test]
fn folded_title_scrolls_once_and_hover_reveals_the_full_title() {
    use crate::config::AgentSidebarToken::{Custom, TerminalTitleStripped};
    use std::time::{Duration, Instant};
    let mut state = fold_shell(|agents| {
        agents.folded_rows[1] = vec![Custom("agent_name".into()), TerminalTitleStripped];
    });
    state.agent_folds.insert("ws_1".into(), true);
    let mut snapshot = fold_snapshot();
    let title = "Review changes in the agent sidebar before shipping";
    snapshot.agents[0].name = Some("wiki-main".into());
    snapshot.agents[1].name = Some("wiki-astra".into());
    snapshot.agents[0].terminal_title_stripped = Some("old".into());
    state.set_snapshot(Box::new(snapshot.clone()));
    state.compose(106, 30).unwrap();
    assert!(!state.tick_agent_titles(Instant::now() + Duration::from_secs(1)));
    snapshot.agents[0].terminal_title_stripped = Some(title.into());
    snapshot.revision += 1;
    let mut next_surface = surface();
    next_surface.projection_revision = snapshot.revision;
    state.set_snapshot(Box::new(snapshot));
    state.set_pane_surface(next_surface);
    let frame = state.compose(106, 30).unwrap();
    let (x, y) = cell_symbol_position(&frame, state.hits.agent_body, "Rev");
    let now = Instant::now();
    assert!(state.tick_agent_titles(now + Duration::from_secs(1)));
    let next = state.compose(106, 30).unwrap();
    let moving = sidebar_line(&next, state.hits.agent_body, y);
    assert!(moving.contains("Rev") && moving.contains('…'), "{moving}");
    assert_ne!(frame_text(&next), frame_text(&frame));
    let moved = |column| {
        RawInputEvent::Mouse(MouseEvent {
            kind: MouseEventKind::Moved,
            column,
            row: y,
            modifiers: KeyModifiers::NONE,
        })
    };
    let hover = state.handle_raw_events(vec![moved(x)]);
    assert!(hover.actions.is_empty());
    assert!(!state.tick_agent_titles(Instant::now() + Duration::from_millis(300)));
    assert!(state.tick_agent_titles(Instant::now() + Duration::from_millis(450)));
    let tip = frame_text(&state.compose(106, 30).unwrap());
    assert!(tip.contains("wiki-main") && tip.contains(title), "{tip}");
    assert!(state.handle_raw_events(vec![moved(0)]).repaint);
    let hidden = frame_text(&state.compose(106, 30).unwrap());
    assert!(!hidden.contains("wiki-main") && hidden.contains("…"));
    assert!(!state.tick_agent_titles(Instant::now() + Duration::from_secs(5)));
}

#[test]
fn folded_title_hover_stays_on_the_same_pane_when_the_title_grows() {
    let mut state = fold_shell(|agents| {
        agents.folded_rows[1] = vec![crate::config::AgentSidebarToken::TerminalTitleStripped];
    });
    state.agent_folds.insert("ws_1".into(), true);
    let mut snapshot = fold_snapshot();
    snapshot.agents[0].terminal_title_stripped = Some("old".into());
    state.set_snapshot(Box::new(snapshot.clone()));
    let frame = state.compose(106, 30).unwrap();
    let (column, row) = cell_symbol_position(&frame, state.hits.agent_body, "old");
    state.handle_raw_events(vec![RawInputEvent::Mouse(MouseEvent {
        kind: MouseEventKind::Moved,
        column,
        row,
        modifiers: KeyModifiers::NONE,
    })]);
    let title = "New title that does not fit in the sidebar";
    snapshot.agents[0].terminal_title_stripped = Some(title.into());
    state.set_snapshot(Box::new(snapshot));
    state.compose(106, 30).unwrap();
    state.tick_agent_titles(std::time::Instant::now() + std::time::Duration::from_secs(1));
    assert!(frame_text(&state.compose(106, 30).unwrap()).contains(title));
}

#[test]
fn folded_title_scroll_preserves_the_collapse_button_and_stops() {
    let mut state = fold_shell(|agents| {
        agents.folded_rows = vec![vec![
            crate::config::AgentSidebarToken::TerminalTitleStripped,
        ]];
        agents.row_gap = 0;
    });
    state.agent_folds.insert("ws_1".into(), true);
    state.compose(106, 30).unwrap();
    let count = usize::from(state.hits.agent_body.height);
    let mut snapshot = fold_snapshot();
    snapshot.agents = (0..count)
        .map(|i| {
            let mut agent = footer_agent(&format!("pane_{i}"), AgentStatus::Idle, i as u64, &[]);
            agent.terminal_title_stripped = Some("old".into());
            agent
        })
        .collect();
    state.set_snapshot(Box::new(snapshot.clone()));
    state.compose(106, 30).unwrap();
    let toggle = state.hits.sidebar_toggle;
    assert_eq!(state.hits.agents.last().unwrap().0.y, toggle.y);
    snapshot.agents.last_mut().unwrap().terminal_title_stripped =
        Some("Long title with a lot more text than fits here".into());
    state.set_snapshot(Box::new(snapshot));
    let first = state.compose(106, 30).unwrap();
    assert_eq!(cell_text(&first, toggle.x, toggle.y), "«");
    let now = std::time::Instant::now();
    let ticks = (1..60)
        .take_while(|i| state.tick_agent_titles(now + std::time::Duration::from_secs(*i)))
        .count();
    assert!((2..59).contains(&ticks));
    let last = state.compose(106, 30).unwrap();
    let line = sidebar_line(&last, state.hits.agent_body, toggle.y);
    assert!(
        line.contains("Long") && line.contains('…') && line.ends_with("here«"),
        "{line}"
    );
}

#[test]
fn agent_title_click_folds_only_its_space_and_unfolds_again() {
    let mut state = fold_shell(|_| {});
    let text = frame_text(&state.compose(106, 30).expect("open frame"));
    for pane in ["pane_1", "pane_2", "pane_3"] {
        assert!(text.contains(&format!("agent {pane}")), "frame: {text}");
    }
    assert_eq!(state.hits.agent_fold_toggles.len(), 2);
    assert_eq!(fold_state_of(&state, "ws_1"), Some(false));

    let (title, endpoint, workspace, _) = state.hits.agent_fold_toggles[0].clone();
    assert_eq!(
        (endpoint, workspace.as_str()),
        (ClientEndpointId::Local, "ws_1")
    );
    let click = left_click(&mut state, title.x + 1, title.y);
    assert!(
        click.actions.is_empty(),
        "the title line must not focus: {:?}",
        click.actions
    );

    let text = frame_text(&state.compose(106, 30).expect("folded frame"));
    assert!(
        !text.contains("agent pane_1") && !text.contains("agent pane_2"),
        "frame: {text}"
    );
    assert!(
        text.contains("agent pane_3"),
        "other spaces keep their cards: {text}"
    );
    assert_eq!(fold_state_of(&state, "ws_1"), Some(true));
    assert_eq!(fold_state_of(&state, "ws_2"), Some(false));

    let title = state.hits.agent_fold_toggles[0].0;
    left_click(&mut state, title.x + 1, title.y);
    let text = frame_text(&state.compose(106, 30).expect("reopened frame"));
    assert!(
        text.contains("agent pane_1") && text.contains("agent pane_2"),
        "frame: {text}"
    );
    assert_eq!(fold_state_of(&state, "ws_1"), Some(false));
}

#[test]
fn agent_card_lines_other_than_the_title_still_focus_the_pane() {
    let focused_pane = |input: ClientShellInput| match &input.actions[..] {
        [ClientShellAction::Endpoint { request, .. }] => match &request.method {
            crate::api::schema::Method::PaneFocus(target) => target.pane_id.clone(),
            method => panic!("expected pane.focus, got {method:?}"),
        },
        actions => panic!("expected one endpoint request, got {actions:?}"),
    };
    let mut state = fold_shell(|_| {});
    state.compose(106, 30).expect("open frame");
    let head = state.hits.agents[0].0;
    assert_eq!(
        state.hits.agent_fold_toggles[0].0.y, head.y,
        "title is the first line"
    );
    assert_eq!(
        focused_pane(left_click(&mut state, head.x + 1, head.y + 1)),
        "pane_1"
    );

    let title = state.hits.agent_fold_toggles[0].0;
    left_click(&mut state, title.x + 1, title.y);
    state.compose(106, 30).expect("folded frame");
    let (head, plain) = (state.hits.agents[0].0, state.hits.agents[1].0);
    assert_eq!(head.height, 2, "folded head keeps title and state");
    assert_eq!(plain.height, 1, "folded plain card is one line");
    assert_eq!(
        focused_pane(left_click(&mut state, head.x + 1, head.y + 1)),
        "pane_1"
    );
    assert_eq!(
        focused_pane(left_click(&mut state, plain.x + 1, plain.y)),
        "pane_2"
    );
}

#[test]
fn start_folded_applies_until_clicked_and_the_click_is_saved() {
    let path = std::env::temp_dir().join(format!("herdr-agent-fold-{}.json", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let config = fold_config(|agents| agents.start_folded = vec!["client-shell".into()]);
    let mut state = fold_shell_from(&config, Some(path.clone()));
    state.compose(106, 30).expect("initial frame");
    assert_eq!(
        fold_state_of(&state, "ws_1"),
        Some(true),
        "listed label starts folded"
    );
    assert_eq!(fold_state_of(&state, "ws_2"), Some(false));
    assert!(
        state.agent_folds.is_empty(),
        "start_folded is a default, not saved state"
    );

    let title = state.hits.agent_fold_toggles[0].0;
    left_click(&mut state, title.x + 1, title.y);
    state.compose(106, 30).expect("unfolded frame");
    assert_eq!(fold_state_of(&state, "ws_1"), Some(false));
    let saved = preferences::load(&path).expect("saved preferences");
    assert_eq!(saved.agent_folds, [("ws_1".to_owned(), false)].into());

    let mut restored = fold_shell_from(&config, Some(path.clone()));
    restored.compose(106, 30).expect("restored frame");
    assert_eq!(
        fold_state_of(&restored, "ws_1"),
        Some(false),
        "the saved click beats start_folded after a restart"
    );
    let title = restored.hits.agent_fold_toggles[0].0;
    left_click(&mut restored, title.x + 1, title.y);
    let saved = preferences::load(&path).expect("saved preferences");
    assert_eq!(saved.agent_folds, [("ws_1".to_owned(), true)].into());

    // A saved fold survives a restart with no start_folded at all.
    let mut again = fold_shell_from(&fold_config(|_| {}), Some(path.clone()));
    again.compose(106, 30).expect("second restored frame");
    assert_eq!(fold_state_of(&again, "ws_1"), Some(true));
    assert_eq!(fold_state_of(&again, "ws_2"), Some(false));
    std::fs::remove_file(path).expect("remove preferences");
}

#[test]
fn folding_stays_off_without_folded_rows_or_toggle_token() {
    let configs = [
        fold_config(|agents| agents.folded_rows.clear()),
        fold_config(|agents| agents.fold_toggle_token = None),
    ];
    for mut config in configs {
        config.ui.sidebar.agents.start_folded = vec!["client-shell".into()];
        let mut state = fold_shell_from(&config, None);
        let text = frame_text(&state.compose(106, 30).expect("frame"));
        assert!(
            text.contains("agent pane_1"),
            "start_folded is ignored: {text}"
        );
        assert!(state.hits.agent_fold_toggles.is_empty());
        let head = state.hits.agents[0].0;
        let click = left_click(&mut state, head.x + 1, head.y);
        let [ClientShellAction::Endpoint { request, .. }] = &click.actions[..] else {
            panic!("the title line should focus the pane: {:?}", click.actions);
        };
        assert!(matches!(
            &request.method,
            crate::api::schema::Method::PaneFocus(target) if target.pane_id == "pane_1"
        ));
    }
}

#[test]
fn agent_folds_are_kept_per_machine_and_only_local_is_saved() {
    use crate::client::endpoint::{ClientEndpointStatus, ProfileId, SavedSshEndpoint};
    let path = std::env::temp_dir().join(format!(
        "herdr-agent-fold-remote-{}.json",
        std::process::id()
    ));
    let _ = std::fs::remove_file(&path);
    let mut state = fold_shell_from(&fold_config(|_| {}), Some(path.clone()));
    let profile = SavedSshEndpoint {
        id: ProfileId::parse("0123456789abcdef0123456789abcdef").unwrap(),
        label: "Build".into(),
        target: "dev@build.example".into(),
        session: "agents".into(),
        enabled: true,
    };
    let remote_id = ClientEndpointId::Ssh(profile.id.clone());
    state.set_endpoint_catalog(&[profile]);
    state.set_endpoint_status(&remote_id, ClientEndpointStatus::Online);
    let mut remote = fold_snapshot();
    remote.boot_id = "remote-boot".into();
    state.set_endpoint_snapshot(&remote_id, Box::new(remote));

    // Both machines have a `ws_1`; the cards come from both, Local first.
    let text = frame_text(&state.compose(100, 40).expect("combined frame"));
    assert_eq!(text.matches("agent pane_1").count(), 2, "frame: {text}");
    let remote_title = state
        .hits
        .agent_fold_toggles
        .iter()
        .find(|(_, endpoint, workspace, _)| *endpoint == remote_id && workspace == "ws_1")
        .map(|(rect, ..)| *rect)
        .expect("remote title line");
    let click = left_click(&mut state, remote_title.x + 1, remote_title.y);
    assert!(
        click.actions.is_empty(),
        "title line must not switch machines: {:?}",
        click.actions
    );

    let text = frame_text(&state.compose(100, 40).expect("remote folded frame"));
    assert_eq!(
        text.matches("agent pane_1").count(),
        1,
        "only the remote ws_1 folded: {text}"
    );
    assert!(state.agent_folds.is_empty());
    assert!(state.remote_agent_folds[&remote_id]["ws_1"]);
    let saved = preferences::load(&path);
    assert!(
        saved.is_none_or(|saved| saved.agent_folds.is_empty()),
        "remote folds are not saved"
    );
    let _ = std::fs::remove_file(path);
}

#[test]
fn snapshot_forgets_saved_agent_folds_of_missing_spaces_only_when_safe() {
    use crate::client::endpoint::ClientEndpointStatus;
    let path = std::env::temp_dir().join(format!(
        "herdr-agent-fold-prune-{}.json",
        std::process::id()
    ));
    let _ = std::fs::remove_file(&path);
    let mut state = fold_shell_from(&fold_config(|_| {}), Some(path.clone()));
    let seed = |state: &mut ClientShellState| {
        state.agent_folds = [("ws_1", true), ("ws_2", false), ("ws_gone", true)]
            .map(|(id, folded)| (id.to_owned(), folded))
            .into();
    };
    state.folded_workspaces.insert("ws_gone".into());
    state.collapsed_groups.insert("group_gone".into());

    // Not Online, or no workspaces yet: nothing is dropped.
    seed(&mut state);
    state.set_endpoint_status(&ClientEndpointId::Local, ClientEndpointStatus::Reconnecting);
    state.set_snapshot(Box::new(fold_snapshot()));
    assert_eq!(state.agent_folds.len(), 3, "offline keeps every fold");
    state.set_endpoint_status(&ClientEndpointId::Local, ClientEndpointStatus::Online);
    let mut empty = fold_snapshot();
    empty.workspaces.clear();
    state.set_snapshot(Box::new(empty));
    assert_eq!(
        state.agent_folds.len(),
        3,
        "empty workspaces keep every fold"
    );
    assert!(preferences::load(&path).is_none_or(|saved| saved.agent_folds.is_empty()));

    // Online with workspaces: only the missing id goes, and the file follows.
    state.set_snapshot(Box::new(fold_snapshot()));
    assert_eq!(
        state.agent_folds,
        [("ws_1".to_owned(), true), ("ws_2".to_owned(), false)].into()
    );
    let saved = preferences::load(&path).expect("saved preferences");
    assert_eq!(
        saved.agent_folds,
        [("ws_1".to_owned(), true), ("ws_2".to_owned(), false)].into()
    );
    // The Spaces panel's own folds are untouched.
    assert!(state.folded_workspaces.contains("ws_gone"));
    assert!(state.collapsed_groups.contains("group_gone"));
    assert_eq!(saved.folded_workspaces, ["ws_gone".to_owned()]);
    assert_eq!(saved.collapsed_groups, ["group_gone".to_owned()]);
    let _ = std::fs::remove_file(path);
}

fn two_band_footer_shell(
    primary_action: Option<&str>,
    sub_action: Option<&str>,
    gap: u16,
) -> ClientShellState {
    let mut state = footer_shell_with(|config| {
        let custom = |name: &str| crate::config::AgentSidebarToken::Custom(name.into());
        let agents = &mut config.ui.sidebar.agents;
        agents.footer = vec![
            vec![custom("title")],
            vec![custom("gap")],
            vec![custom("x"), custom("reset")],
        ];
        agents.footer_position = crate::config::AgentFooterPositionConfig::Bottom;
        agents.footer_plugin_action = primary_action.map(str::to_owned);
        agents.footer_bar_gap = gap;
        agents.footer_sub = vec![
            vec![custom("sys_title")],
            vec![custom("gap")],
            vec![custom("sys_cpu_lbl"), custom("sys_cpu")],
        ];
        agents.footer_sub_plugin_action = sub_action.map(str::to_owned);
    });
    let mut snap = state.snapshot.as_ref().expect("snapshot").clone();
    snap.workspaces[0].tokens = vec![
        ("sys_title".into(), "stats".into()),
        ("sys_cpu_lbl".into(), "CPU".into()),
        ("sys_cpu".into(), "▰▱▱▱▱▱  8%".into()),
    ];
    snap.revision += 1;
    let mut surf = surface();
    surf.projection_revision = snap.revision;
    state.set_snapshot(snap);
    state.set_pane_surface(surf);
    state
}

#[test]
fn bottom_footer_and_footer_sub_draw_two_line_band_with_gap() {
    let mut state = two_band_footer_shell(None, None, 1);
    let frame = state.compose(106, 30).expect("two-band frame");
    let layout = state.layout(106, 30);

    assert_eq!(
        layout.footer_gap,
        Rect::new(layout.footer_bar.x, 27, layout.footer_bar.width, 1)
    );
    assert_eq!(
        layout.footer_bar,
        Rect::new(layout.footer_bar.x, 28, layout.footer_bar.width, 1)
    );
    assert_eq!(
        layout.footer_sub_bar,
        Rect::new(layout.footer_bar.x, 29, layout.footer_bar.width, 1)
    );
    assert_eq!(
        sidebar_line(&frame, layout.footer_bar, 28),
        "quota │ X1 2d2h"
    );
    assert_eq!(
        sidebar_line(&frame, layout.footer_sub_bar, 29),
        "stats │ CPU ▰▱▱▱▱▱  8%"
    );
    assert_eq!(sidebar_line(&frame, layout.footer_gap, 27), "");

    let sidebar = layout.sidebar;
    assert!(
        (0..30).all(|y| {
            let line = sidebar_line(&frame, sidebar, y);
            !line.contains("quota") && !line.contains("stats")
        }),
        "Agent panel draws neither bottom band"
    );
    assert_eq!(
        state.hits.agent_body.bottom(),
        state.hits.sidebar_toggle.bottom(),
        "Agent list keeps all panel rows"
    );

    state.sidebar_collapsed = true;
    let collapsed = state.compose(106, 30).expect("collapsed two-band frame");
    let layout = state.layout(106, 30);
    assert!(layout.footer_bar.x > 0);
    assert_eq!(
        sidebar_line(&collapsed, layout.footer_bar, 28),
        "quota │ X1 2d2h"
    );
    assert_eq!(
        sidebar_line(&collapsed, layout.footer_sub_bar, 29),
        "stats │ CPU ▰▱▱▱▱▱  8%"
    );
}

#[test]
fn footer_sub_draws_alone_at_bottom_while_primary_footer_stays_in_sidebar() {
    let mut state = two_band_footer_shell(
        Some("herdr-agent-quota.refresh"),
        Some("herdr-system-stats.refresh"),
        0,
    );
    state.config.agents.footer_position = crate::config::AgentFooterPositionConfig::Sidebar;
    let frame = state.compose(106, 30).expect("split footer frame");
    let layout = state.layout(106, 30);

    assert!(layout.footer_bar.is_empty());
    assert_eq!(layout.footer_sub_bar.y, 29);
    assert_eq!(layout.footer_sub_bar.height, 1);
    assert_eq!(
        sidebar_line(&frame, layout.footer_sub_bar, 29),
        "stats │ CPU ▰▱▱▱▱▱  8%"
    );

    let sidebar = layout.sidebar;
    assert!(
        (0..30).any(|y| sidebar_line(&frame, sidebar, y).contains("quota")),
        "primary footer stays pinned inside the Agent panel"
    );
    assert!(
        (0..30).all(|y| !sidebar_line(&frame, sidebar, y).contains("stats")),
        "footer_sub never renders inside the Agent panel"
    );
    assert_eq!(state.hits.agent_footer.x, sidebar.x);
    assert!(!state.hits.agent_footer.is_empty());
    assert_eq!(state.hits.agent_footer_sub, layout.footer_sub_bar);
}

#[test]
fn footer_sub_falls_back_to_workspace_metadata_tokens_when_no_agent_reports_them() {
    let mut state = two_band_footer_shell(None, None, 0);
    let mut snap = state.snapshot.as_ref().expect("snapshot").clone();
    snap.agents.clear();
    snap.workspaces[0].tokens = vec![
        ("sys_title".into(), "stats".into()),
        ("sys_cpu_lbl".into(), "CPU".into()),
        ("sys_cpu".into(), "▰▰▰▱▱▱ 50%".into()),
    ];
    snap.revision += 1;
    let mut surf = surface();
    surf.projection_revision = snap.revision;
    state.set_snapshot(snap);
    state.set_pane_surface(surf);

    let frame = state.compose(106, 30).expect("workspace fallback frame");
    let sub = state.layout(106, 30).footer_sub_bar;
    assert_eq!(sidebar_line(&frame, sub, sub.y), "stats │ CPU ▰▰▰▱▱▱ 50%");
}

#[test]
fn footer_bar_and_footer_sub_bar_click_and_flash_independently() {
    let is_reversed = |frame: &FrameData, bar: Rect| {
        (bar.x..bar.right()).all(|x| {
            frame.cells[bar.y as usize * frame.width as usize + x as usize].modifier
                & Modifier::REVERSED.bits()
                != 0
        })
    };
    let is_unreversed = |frame: &FrameData, bar: Rect| {
        (bar.x..bar.right()).all(|x| {
            frame.cells[bar.y as usize * frame.width as usize + x as usize].modifier
                & Modifier::REVERSED.bits()
                == 0
        })
    };

    let mut state = two_band_footer_shell(
        Some("herdr-agent-quota.refresh"),
        Some("herdr-system-stats.refresh"),
        1,
    );
    state.compose(106, 30).expect("initial two-band frame");
    let layout = state.layout(106, 30);
    assert_eq!(state.hits.agent_footer, layout.footer_bar);
    assert_eq!(state.hits.agent_footer_sub, layout.footer_sub_bar);

    // Click footer_sub_bar -> invokes footer_sub_plugin_action and flashes ONLY footer_sub_bar.
    let sub_click = left_click(
        &mut state,
        layout.footer_sub_bar.x + 2,
        layout.footer_sub_bar.y,
    );
    let [ClientShellAction::Endpoint { request, .. }] = &sub_click.actions[..] else {
        panic!("expected one endpoint request, got {:?}", sub_click.actions);
    };
    let crate::api::schema::Method::PluginActionInvoke(params) = &request.method else {
        panic!("expected plugin.action.invoke");
    };
    assert_eq!(params.action_id, "herdr-system-stats.refresh");
    assert!(state.agent_footer_flash_until.is_none());
    let sub_deadline = state
        .agent_footer_sub_flash_until
        .expect("sub-footer flash deadline");

    let sub_flash_frame = state.compose(106, 30).expect("sub flash frame");
    assert!(is_reversed(&sub_flash_frame, layout.footer_sub_bar));
    assert!(is_unreversed(&sub_flash_frame, layout.footer_bar));

    // Expire sub-footer flash, then click footer_bar -> flashes ONLY footer_bar.
    assert!(state.tick_agent_footer_flash(sub_deadline));
    assert!(state.agent_footer_sub_flash_until.is_none());

    let bar_click = left_click(&mut state, layout.footer_bar.x + 2, layout.footer_bar.y);
    let [ClientShellAction::Endpoint { request, .. }] = &bar_click.actions[..] else {
        panic!("expected one endpoint request, got {:?}", bar_click.actions);
    };
    let crate::api::schema::Method::PluginActionInvoke(params) = &request.method else {
        panic!("expected plugin.action.invoke");
    };
    assert_eq!(params.action_id, "herdr-agent-quota.refresh");
    assert!(state.agent_footer_flash_until.is_some());
    assert!(state.agent_footer_sub_flash_until.is_none());

    let bar_flash_frame = state.compose(106, 30).expect("primary flash frame");
    assert!(is_reversed(&bar_flash_frame, layout.footer_bar));
    assert!(is_unreversed(&bar_flash_frame, layout.footer_sub_bar));
}

#[test]
fn bottom_footer_and_footer_sub_survive_unavailable_frame_with_resize_mode() {
    let mut state = two_band_footer_shell(
        Some("herdr-agent-quota.refresh"),
        Some("herdr-system-stats.refresh"),
        1,
    );
    state.pane_surface = None;
    state.mode = ClientShellMode::Resize;

    let frame = state.compose(106, 30).expect("unavailable resize frame");
    let layout = state.layout(106, 30);
    assert_eq!(layout.footer_gap.y, 27);
    assert_eq!(layout.footer_bar.y, 28);
    assert_eq!(layout.footer_sub_bar.y, 29);

    assert_eq!(
        sidebar_line(&frame, layout.footer_bar, 28),
        "quota │ X1 2d2h"
    );
    assert_eq!(
        sidebar_line(&frame, layout.footer_sub_bar, 29),
        "stats │ CPU ▰▱▱▱▱▱  8%"
    );
    assert_eq!(sidebar_line(&frame, layout.footer_gap, 27), "");
    assert!(
        sidebar_line(&frame, Rect::new(0, 0, 106, 30), 26).contains("RESIZE"),
        "mode bar sits above footer_gap, footer_bar, and footer_sub_bar"
    );
    assert_eq!(state.hits.agent_footer, layout.footer_bar);
    assert_eq!(state.hits.agent_footer_sub, layout.footer_sub_bar);
}
