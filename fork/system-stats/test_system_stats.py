from __future__ import annotations

import json
import socket
import tempfile
import threading
import tomllib
import unittest
from pathlib import Path

import system_stats


class FormatBarAndRulesTests(unittest.TestCase):
    def test_format_bar_and_rule_thresholds_have_zero_false_positives(self) -> None:
        self.assertEqual(system_stats.format_bar(-5), "▱▱▱▱▱▱  0%")
        self.assertEqual(system_stats.format_bar(0), "▱▱▱▱▱▱  0%")
        self.assertEqual(system_stats.format_bar(8), "▰▱▱▱▱▱  8%")
        self.assertEqual(system_stats.format_bar(50), "▰▰▰▱▱▱ 50%")
        self.assertEqual(system_stats.format_bar(99), "▰▰▰▰▰▱ 99%")
        self.assertEqual(system_stats.format_bar(100), "▰▰▰▰▰▰ 100%")
        self.assertEqual(system_stats.format_bar(120), "▰▰▰▰▰▰ 100%")

        for pct in range(0, 101):
            bar = system_stats.format_bar(pct)
            fg = system_stats.classify_meter_fg(bar)
            if pct <= 69:
                expected = "#82d978"
            elif pct <= 89:
                expected = "#e4b957"
            else:
                expected = "#f16f7e"
            self.assertEqual(
                fg,
                expected,
                f"pct={pct} bar={bar!r} classified as {fg}, expected {expected}",
            )

    def test_token_count_stays_within_herdr_per_request_limit(self) -> None:
        self.assertEqual(len(system_stats.ALL_TOKEN_KEYS), 12)
        self.assertLessEqual(len(system_stats.ALL_TOKEN_KEYS), 16)
        tokens = system_stats.build_tokens(
            cpu_pct=14,
            mem=(42, "7.5/17.8G"),
            gpu=(23, "1.8/8.0G"),
            c_drive=(68, "340/500G"),
        )
        self.assertEqual(set(tokens.keys()), set(system_stats.ALL_TOKEN_KEYS))
        self.assertEqual(tokens["sys_title"], "stats")
        self.assertEqual(len("stats"), 5)


class ProcAndGpuParsingTests(unittest.TestCase):
    def test_proc_stat_parsing_and_cpu_delta(self) -> None:
        t1 = system_stats.parse_proc_stat(
            "cpu  1000 100 300 8000 600 0 0 0 50 10\ncpu0 500 50 150 4000 300 0 0 0 0 0\n"
        )
        t2 = system_stats.parse_proc_stat(
            "cpu  1150 100 350 8700 700 0 0 0 50 10\ncpu0 575 50 175 4350 350 0 0 0 0 0\n"
        )
        self.assertIsNotNone(t1)
        self.assertIsNotNone(t2)
        assert t1 is not None and t2 is not None
        # total_d = (1150+100+350+8700+700) - (1000+100+300+8000+600) = 11000 - 10000 = 1000
        # idle_d = (8700+700) - (8000+600) = 9400 - 8600 = 800 -> busy = 200 / 1000 = 20%
        self.assertEqual(system_stats.compute_cpu_pct(t1, t2), 20)

    def test_proc_meminfo_parsing(self) -> None:
        meminfo = (
            "MemTotal:       16777216 kB\n"
            "MemFree:         2097152 kB\n"
            "MemAvailable:   10485760 kB\n"
            "Buffers:          524288 kB\n"
        )
        parsed = system_stats.parse_proc_meminfo(meminfo)
        self.assertEqual(parsed, (38, "6.0/16.0G"))

    def test_nvidia_smi_csv_parsing(self) -> None:
        self.assertEqual(
            system_stats.parse_nvidia_smi_line(" 37 , 2048 , 8192 "),
            (37, "2.0/8.0G"),
        )
        self.assertIsNone(system_stats.parse_nvidia_smi_line("[Not Supported], N/A, N/A"))


class ConfigureTomlTests(unittest.TestCase):
    def test_inserts_into_existing_agents_section_preserving_comments_and_quota_footer(
        self,
    ) -> None:
        original = (
            "# top comment\n"
            "[ui]\n"
            "sidebar_width = 28\n\n"
            "[ui.sidebar.agents]\n"
            "# keep my comment\n"
            'rows = [["state_icon", "agent"]]\n'
            'footer = [["$usage_title"], ["$usage_5h"]] # herdr-agent-usage-footer\n'
            'footer_plugin_action = "herdr-agent-usage.refresh"\n'
            'footer_position = "bottom"\n'
            "footer_bar_gap = 1\n\n"
            "[ui.sidebar.agents.rows_by_agent]\n"
            'claude = [["agent"]]\n'
        )
        updated = system_stats.configure_toml_text(original)
        self.assertIn("# top comment\n", updated)
        self.assertIn("# keep my comment\n", updated)
        self.assertIn(
            'footer = [["$usage_title"], ["$usage_5h"]] # herdr-agent-usage-footer\n',
            updated,
        )
        self.assertIn(system_stats.FOOTER_SUB_LINE, updated)
        self.assertIn(system_stats.FOOTER_SUB_ACTION_LINE, updated)

        # Idempotent on second application.
        self.assertEqual(system_stats.configure_toml_text(updated), updated)

        parsed = tomllib.loads(updated)
        agents = parsed["ui"]["sidebar"]["agents"]
        self.assertEqual(
            agents["footer_sub_plugin_action"], "herdr-system-stats.refresh"
        )
        self.assertEqual(len(agents["footer_sub"]), 5)
        self.assertEqual(agents["footer_plugin_action"], "herdr-agent-usage.refresh")

    def test_replaces_multiline_existing_footer_sub_idempotently(self) -> None:
        original = (
            "[ui.sidebar.agents]\n"
            "footer_sub = [\n"
            '  ["$old_one"],\n'
            '  ["$old_two"],\n'
            "]\n"
            'footer_sub_plugin_action = "old.action"\n'
        )
        updated = system_stats.configure_toml_text(original)
        self.assertNotIn("$old_one", updated)
        self.assertNotIn("old.action", updated)
        parsed = tomllib.loads(updated)
        self.assertEqual(len(parsed["ui"]["sidebar"]["agents"]["footer_sub"]), 5)
        self.assertEqual(
            parsed["ui"]["sidebar"]["agents"]["footer_sub_plugin_action"],
            "herdr-system-stats.refresh",
        )


class MockUnixHerdrServer:
    """Minimal one-request-per-connection AF_UNIX mock matching Herdr's server."""

    def __init__(self, socket_path: Path) -> None:
        self.socket_path = socket_path
        self.workspaces: list[str] = ["ws_1", "ws_2"]
        self.limit_workspaces: set[str] = set()
        self.requests: list[dict] = []
        self._stop = False
        self._sock = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        self._sock.bind(str(socket_path))
        self._sock.listen(16)
        self._sock.settimeout(0.1)
        self._thread = threading.Thread(target=self._serve, daemon=True)
        self._thread.start()

    def _serve(self) -> None:
        while not self._stop:
            try:
                conn, _ = self._sock.accept()
            except TimeoutError:
                continue
            except OSError:
                break
            with conn:
                data = b""
                while b"\n" not in data:
                    chunk = conn.recv(65536)
                    if not chunk:
                        break
                    data += chunk
                if not data:
                    continue
                req = json.loads(data.decode("utf-8").splitlines()[0])
                self.requests.append(req)
                req_id = req["id"]
                method = req["method"]
                params = req.get("params", {})
                if method == "workspace.list":
                    resp = {
                        "id": req_id,
                        "result": {
                            "type": "workspace_list",
                            "workspaces": [
                                {"workspace_id": ws_id} for ws_id in self.workspaces
                            ],
                        },
                    }
                elif method == "workspace.report_metadata":
                    ws_id = params["workspace_id"]
                    if ws_id in self.limit_workspaces and any(
                        v is not None for v in params["tokens"].values()
                    ):
                        resp = {
                            "id": req_id,
                            "error": {
                                "code": "metadata_token_limit",
                                "message": "workspace metadata may contain at most 32 tokens",
                            },
                        }
                    elif ws_id not in self.workspaces:
                        resp = {
                            "id": req_id,
                            "error": {
                                "code": "workspace_not_found",
                                "message": f"workspace not found: {ws_id}",
                            },
                        }
                    else:
                        resp = {"id": req_id, "result": {"type": "ok"}}
                else:
                    resp = {
                        "id": req_id,
                        "error": {"code": "unknown_method", "message": method},
                    }
                conn.sendall((json.dumps(resp) + "\n").encode("utf-8"))

    def close(self) -> None:
        self._stop = True
        try:
            self._sock.close()
        except OSError:
            pass
        self._thread.join(timeout=1.0)


class SocketPublisherTests(unittest.TestCase):
    def test_publishes_dedupes_falls_back_on_limit_and_cleans_up_previous_workspace(
        self,
    ) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            sock_path = Path(tmp) / "herdr.sock"
            server = MockUnixHerdrServer(sock_path)
            try:
                publisher = system_stats.MetadataPublisher(sock_path)
                tokens_a = system_stats.build_tokens(
                    cpu_pct=8,
                    mem=(40, "6.4/16.0G"),
                    gpu=None,
                    c_drive=(50, "250/500G"),
                )

                # First publish targets ws_1 with <= 16 keys and source "herdr-system-stats".
                self.assertTrue(publisher.publish(tokens_a))
                reports = [
                    r for r in server.requests if r["method"] == "workspace.report_metadata"
                ]
                self.assertEqual(len(reports), 1)
                self.assertEqual(reports[0]["params"]["workspace_id"], "ws_1")
                self.assertEqual(
                    reports[0]["params"]["source"], "herdr-system-stats"
                )
                self.assertLessEqual(len(reports[0]["params"]["tokens"]), 16)

                # Identical tokens on the same workspace skip workspace.report_metadata completely.
                server.requests.clear()
                self.assertFalse(publisher.publish(tokens_a))
                self.assertEqual(
                    [r["method"] for r in server.requests],
                    ["workspace.list"],
                )

                # If ws_1 hits metadata_token_limit on changed tokens, falls back to ws_2
                # and sends a cleanup patch (all 12 keys -> null) to ws_1!
                server.limit_workspaces.add("ws_1")
                server.requests.clear()
                tokens_b = system_stats.build_tokens(
                    cpu_pct=75,
                    mem=(40, "6.4/16.0G"),
                    gpu=None,
                    c_drive=(50, "250/500G"),
                )
                self.assertTrue(publisher.publish(tokens_b))
                reports = [
                    r for r in server.requests if r["method"] == "workspace.report_metadata"
                ]
                self.assertEqual(
                    [r["params"]["workspace_id"] for r in reports],
                    ["ws_1", "ws_2", "ws_1"],
                )
                cleanup_tokens = reports[2]["params"]["tokens"]
                self.assertEqual(len(cleanup_tokens), 12)
                self.assertTrue(all(v is None for v in cleanup_tokens.values()))

                # Subsequent identical tick while on fallback ws_2 also dedupes cleanly!
                server.requests.clear()
                self.assertFalse(publisher.publish(tokens_b))
                self.assertEqual(
                    [r["method"] for r in server.requests],
                    ["workspace.list"],
                )
            finally:
                server.close()


if __name__ == "__main__":
    unittest.main()
