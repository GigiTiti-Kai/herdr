use super::*;
use crate::api::schema::{Method, Request, TabTransferParams, TabTransferSelection};
use std::os::unix::fs::PermissionsExt;
use std::sync::mpsc::Receiver;

const READY: &str = r#"echo '{"v":1,"ready":true}'"#;

fn fixture(script: Option<&str>) -> HeadlessServer {
    let mut server = test_headless_server();
    let mut ws = crate::workspace::Workspace::test_new("from");
    ws.test_add_tab(Some("keep"));
    ws.switch_tab(0);
    server.app.state.workspaces = vec![ws];
    server.app.state.ensure_test_terminals();
    server.app.state.active = Some(0);
    server.app.state.mode = app::Mode::Terminal;
    if let Some(body) = script {
        let guard = server
            .client_socket_path
            .with_file_name("guard with spaces");
        let socket = server.client_socket_path.with_file_name("api.sock");
        let script = format!(
            r#"#!/bin/sh
test "$#" = 0 && test -x "$HERDR" && test -n "$HOME" && test -z "$HERDR_SESSION$HERDR_CLIENT_SOCKET_PATH" || exit 1
IFS= read -r payload || exit 1
if IFS= read -r extra; then exit 1; fi
printf '%s\n' "$payload" >"$HERDR_SOCKET_PATH.request"
{body}
"#
        );
        fs::write(&guard, script).unwrap();
        fs::set_permissions(&guard, fs::Permissions::from_mode(0o700)).unwrap();
        server.tab_move_guard = Some((guard, socket));
    }
    server
}

fn request(server: &HeadlessServer) -> Request {
    let pane = server.app.state.workspaces[0].tabs[0].root_pane;
    Request {
        id: "move".into(),
        method: Method::TabTransfer(TabTransferParams {
            workspace_id: server.app.public_workspace_id(0),
            label: "destination".into(),
            tabs: vec![TabTransferSelection {
                tab_id: server.app.public_tab_id(0, 0).unwrap(),
                pane_ids: vec![server.app.public_pane_id(0, pane).unwrap()],
            }],
        }),
    }
}

fn submit(server: &mut HeadlessServer) -> Receiver<String> {
    let (respond_to, rx) = std::sync::mpsc::channel();
    server.handle_api_request_with_shutdown_check(api::ApiRequestMessage {
        request: request(server),
        respond_to,
        response_write_complete: None,
    });
    rx
}

async fn dispatch_next(server: &mut HeadlessServer) {
    let event = tokio::time::timeout(Duration::from_secs(12), server.server_event_rx.recv())
        .await
        .unwrap()
        .unwrap();
    server.handle_server_event(event);
}

#[tokio::test]
async fn tab_transfer_guard_denied() {
    for body in [
        None,
        Some("exit 1"),
        Some("echo broken"),
        Some("echo '[1,true]'"),
        Some("echo '{\"v\":1,\"ready\":true,\"other\":1}'"),
        Some("echo '{\"v\":1,\"ready\":false}'"),
        Some("echo '{\"v\":1,\"ready\":true}'; exit 1"),
        Some("printf '%4097s' ' '; echo '{\"v\":1,\"ready\":true}'"),
    ] {
        let mut server = fixture(body);
        let rx = submit(&mut server);
        if body.is_some() {
            dispatch_next(&mut server).await;
        }
        let response: api::schema::ErrorResponse =
            serde_json::from_str(&rx.try_recv().unwrap()).unwrap();
        assert_eq!(response.error.code, "tab_transfer_guard_denied");
        assert_eq!(server.app.state.workspaces.len(), 1);
        assert_eq!(server.app.state.workspaces[0].tabs.len(), 2);
    }
}

#[tokio::test]
async fn tab_transfer_stale() {
    for case in ["split", "closed", "reassigned", "shutdown", "late"] {
        let mut server = fixture(Some(READY));
        let rx = submit(&mut server);
        let busy = submit(&mut server);
        assert!(busy.try_recv().unwrap().contains("tab_transfer_busy"));
        let ws = &mut server.app.state.workspaces[0];
        match case {
            "split" => {
                ws.test_split(ratatui::layout::Direction::Vertical);
            }
            "closed" => {
                ws.tabs.remove(0);
            }
            "reassigned" => {
                let tab = &mut ws.tabs[0];
                tab.panes
                    .get_mut(&tab.root_pane)
                    .unwrap()
                    .attached_terminal_id = crate::terminal::TerminalId::alloc();
            }
            "shutdown" => server.shutting_down = true,
            _ => server.pending_tab_transfer.as_mut().unwrap().deadline = Instant::now(),
        }
        dispatch_next(&mut server).await;
        let response: api::schema::ErrorResponse =
            serde_json::from_str(&rx.try_recv().unwrap()).unwrap();
        if !matches!(case, "shutdown" | "late") {
            assert_eq!(response.error.code, "tab_transfer_stale");
        }
        assert_eq!(server.app.state.workspaces.len(), 1);
    }
}

#[tokio::test]
async fn tab_transfer_clients() {
    let mut server = fixture(Some(READY));
    let source = server.app.public_tab_id(0, 0).unwrap();
    let other = server.app.public_tab_id(0, 1).unwrap();
    let tab = &server.app.state.workspaces[0].tabs[0];
    let terminal = tab.terminal_id(tab.root_pane).unwrap().clone();
    let (runtime, mut rx) = crate::terminal::TerminalRuntime::test_with_channel(80, 23);
    server
        .app
        .terminal_runtimes
        .insert(terminal.clone(), runtime);
    let _first = connect_matching_test_shell(&mut server, 1);
    let _second = connect_matching_test_shell(&mut server, 2);
    let _inactive = connect_matching_test_shell(&mut server, 3);
    server.set_client_shell_surface_active(3, false);
    server.focus_shell_client_on_tab(2, &other);
    server.claim_shell_tab_geometry(1, false);
    server.claim_shell_tab_geometry(2, false);
    let result = submit(&mut server);
    assert!(
        !server.handle_server_event(ServerEvent::TabTransferChecked {
            sequence: 0,
            ready: true
        })
    );
    assert!(result.try_recv().is_err());
    server.app.state.switch_tab(1);
    dispatch_next(&mut server).await;
    let response: api::schema::SuccessResponse =
        serde_json::from_str(&result.try_recv().unwrap()).unwrap();
    let api::schema::ResponseResult::TabTransfer { transfer } = response.result else {
        panic!("missing transfer")
    };
    let moved = &transfer.tabs[0];
    let path = server.client_socket_path.with_file_name("api.sock");
    let payload: serde_json::Value =
        serde_json::from_slice(&fs::read(path.with_extension("sock.request")).unwrap()).unwrap();
    assert_eq!(
        payload,
        serde_json::json!({"v":1,"socket":path,"workspace_id":server.app.public_workspace_id(0),"tabs":[{"tab_id":source,"panes":[{"pane_id":moved.panes[0].previous_pane_id,"terminal_id":terminal.to_string()}]}]})
    );
    assert_eq!(server.app.state.active, Some(0));
    for id in [1, 3] {
        assert_eq!(
            server.shell_tab_id_for_client(id).as_ref(),
            Some(&moved.tab_id)
        );
    }
    assert_eq!(server.shell_tab_id_for_client(2).as_ref(), Some(&other));
    assert_eq!(server.tab_geometry_controllers[&moved.tab_id], 1);
    assert_eq!(server.tab_geometry_controllers[&other], 2);
    assert!(!server.tab_geometry_controllers.contains_key(&source));
    for id in [2, 3, 1] {
        server.handle_server_event(ServerEvent::ClientShellPaneInput {
            client_id: id,
            pane_id: moved.panes[0].pane_id.clone(),
            events: vec![protocol::ClientPaneInputEvent::TextCommit(id.to_string())],
        });
    }
    assert_eq!(rx.try_recv().unwrap(), "1");
    assert!(rx.try_recv().is_err());
    shutdown_test_runtimes(&mut server);
}

#[tokio::test]
async fn tab_transfer_endpoint_rechecks_origin() {
    for case in ["ready", "denied", "disconnected", "reactivated", "renewed"] {
        let mut server = fixture(Some(if case == "denied" { "exit 1" } else { READY }));
        if case == "ready" {
            let popup = crate::terminal::TerminalRuntime::test_with_screen_bytes(40, 12, b"popup");
            server.app.install_test_popup_runtime(popup);
            server.popup_owner_tab_id = server.app.public_tab_id(0, 0);
        }
        let (control, _render) = connect_matching_test_shell(&mut server, 9);
        client_shell_snapshot(&control);
        server.handle_server_event(ServerEvent::ClientShellEndpointRequest {
            client_id: 9,
            boot_id: server.client_shell_boot_id.clone(),
            request: Box::new(request(&server)),
        });
        if case == "disconnected" {
            server.handle_server_event(ServerEvent::ClientDisconnected { client_id: 9 });
        } else if case == "reactivated" {
            server.set_client_shell_surface_active(9, false);
            server.set_client_shell_surface_active(9, true);
        } else if case == "renewed" {
            server.set_client_shell_surface_active(9, true);
        } else if case == "ready" {
            // An unrelated tab rename also advances the projection during rendering.
            server
                .clients
                .get_mut(&9)
                .unwrap()
                .shell_projection_revision += 1;
        }
        dispatch_next(&mut server).await;
        dispatch_next(&mut server).await;
        assert_eq!(
            server.app.state.workspaces.len(),
            if case == "ready" { 2 } else { 1 },
            "{case}"
        );
        if matches!(case, "ready" | "denied") {
            let ServerMessage::ClientShellEndpointResponseChunk { data, .. } =
                read_server_message(control.recv_timeout(Duration::from_secs(1)).unwrap())
            else {
                panic!("expected response")
            };
            let response: serde_json::Value = serde_json::from_slice(&data).unwrap();
            assert_eq!(response["id"], "move");
            if case == "ready" {
                assert_eq!(response["result"]["type"], "tab_transfer");
                assert!(server.app.state.popup_pane.is_some());
                assert_eq!(server.popup_owner_tab_id, server.app.public_tab_id(1, 0));
            } else {
                assert_eq!(response["error"]["code"], "tab_transfer_guard_denied");
            }
        }
        shutdown_test_runtimes(&mut server);
    }
}

#[tokio::test]
async fn tab_transfer_synchronous_dispatch_cannot_bypass_guard() {
    let mut server = fixture(Some(READY));
    let response = server.app.handle_api_request(request(&server));
    assert!(response.contains("invalid_request"));
    assert_eq!(server.app.state.workspaces.len(), 1);
}

#[tokio::test]
async fn tab_transfer_guard_bounds_child_and_inherited_pipes() {
    for command in ["exec sleep 30", "sleep 30 &"] {
        let server = fixture(Some(&format!("{READY}\n{command}")));
        let (guard, socket) = server.tab_move_guard.as_ref().unwrap();
        let result = tokio::time::timeout(
            Duration::from_secs(3),
            super::super::tab_transfer::check_guard(
                guard,
                socket,
                b"{}\n",
                Instant::now() + Duration::from_millis(300),
            ),
        )
        .await
        .unwrap();
        assert!(!result.unwrap());
        assert!(socket.with_extension("sock.request").exists());
    }
}
