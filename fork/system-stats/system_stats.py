#!/usr/bin/env python3
"""Lightweight CPU, Memory, GPU, and C: drive usage publisher for Herdr footer_sub."""

from __future__ import annotations

import argparse
import fcntl
import json
import os
import re
import shutil
import signal
import socket
import subprocess
import sys
import tempfile
import threading
import time
from pathlib import Path
from typing import Any

PLUGIN_ID = "herdr-system-stats"
METADATA_SOURCE = "herdr-system-stats"
FOOTER_SUB_MARKER = "# herdr-system-stats-footer-sub"
FOOTER_SUB_ACTION = "herdr-system-stats.refresh"

ALL_TOKEN_KEYS: tuple[str, ...] = (
    "sys_title",
    "sys_cpu_lbl",
    "sys_cpu",
    "sys_mem_lbl",
    "sys_mem",
    "sys_mem_sub",
    "sys_gpu_lbl",
    "sys_gpu",
    "sys_gpu_sub",
    "sys_c_lbl",
    "sys_c",
    "sys_c_sub",
)

METER_RULES: tuple[tuple[str, str], ...] = (
    ("100%", "#f16f7e"),
    ("▱ 9", "#f16f7e"),
    ("▰ 9", "#f16f7e"),
    ("▱ 8", "#e4b957"),
    ("▰ 8", "#e4b957"),
    ("▱ 7", "#e4b957"),
    ("▰ 7", "#e4b957"),
)

_METER_RULES_TOML = ", ".join(
    f'{{ contains = "{needle}", fg = "{fg}" }}' for needle, fg in METER_RULES
)


def _meter_row_toml(label_tok: str, bar_tok: str, sub_tok: str | None = None) -> str:
    items = [
        f'{{ token = "${label_tok}", fg = "#e9e9f0" }}',
        f'{{ token = "${bar_tok}", fg = "#82d978", rules = [{_METER_RULES_TOML}] }}',
    ]
    if sub_tok is not None:
        items.append(f'{{ token = "${sub_tok}", fg = "#bac2de" }}')
    return f"[{', '.join(items)}]"


FOOTER_SUB_ROWS_TOML = ", ".join(
    (
        '[{ token = "$sys_title", fg = "#bac2de", bold = true, dim = false }]',
        _meter_row_toml("sys_cpu_lbl", "sys_cpu"),
        _meter_row_toml("sys_mem_lbl", "sys_mem", "sys_mem_sub"),
        _meter_row_toml("sys_gpu_lbl", "sys_gpu", "sys_gpu_sub"),
        _meter_row_toml("sys_c_lbl", "sys_c", "sys_c_sub"),
    )
)
FOOTER_SUB_LINE = f"footer_sub = [{FOOTER_SUB_ROWS_TOML}] {FOOTER_SUB_MARKER}"
FOOTER_SUB_ACTION_LINE = f'footer_sub_plugin_action = "{FOOTER_SUB_ACTION}"'


def default_state_dir() -> Path:
    override = os.environ.get("HERDR_SYS_STATE_DIR") or os.environ.get(
        "HERDR_PLUGIN_STATE_DIR"
    )
    if override:
        return Path(override)
    xdg = os.environ.get("XDG_STATE_HOME")
    base = Path(xdg) if xdg else Path.home() / ".local" / "state"
    return base / "herdr" / "plugins" / PLUGIN_ID


def default_config_dir() -> Path:
    xdg = os.environ.get("XDG_CONFIG_HOME")
    base = Path(xdg) if xdg else Path.home() / ".config"
    return base / "herdr"


def default_config_path() -> Path:
    override = os.environ.get("HERDR_CONFIG_PATH")
    if override:
        return Path(override)
    return default_config_dir() / "config.toml"


def atomic_write_text(path: Path, content: str) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    fd, tmp_name = tempfile.mkstemp(
        prefix=f".{path.name}.", dir=str(path.parent), text=True
    )
    try:
        with os.fdopen(fd, "w", encoding="utf-8") as handle:
            handle.write(content)
        os.replace(tmp_name, path)
    except BaseException:
        try:
            os.unlink(tmp_name)
        except OSError:
            pass
        raise


def save_socket_env(state_dir: Path | None = None) -> None:
    sock = os.environ.get("HERDR_SOCKET_PATH", "").strip()
    if not sock:
        return
    target_dir = state_dir or default_state_dir()
    atomic_write_text(
        target_dir / "env.json",
        json.dumps({"socket_path": sock}, indent=2) + "\n",
    )


def resolve_socket_path(state_dir: Path | None = None) -> Path:
    env_sock = os.environ.get("HERDR_SOCKET_PATH", "").strip()
    if env_sock:
        return Path(env_sock)
    target_dir = state_dir or default_state_dir()
    env_file = target_dir / "env.json"
    try:
        data = json.loads(env_file.read_text(encoding="utf-8"))
        saved = data.get("socket_path")
        if isinstance(saved, str) and saved.strip():
            return Path(saved.strip())
    except (OSError, ValueError, TypeError):
        pass
    return default_config_dir() / "herdr.sock"


def format_bar(pct: int) -> str:
    clamped = max(0, min(100, int(pct)))
    if clamped == 0:
        filled = 0
    elif clamped >= 100:
        filled = 6
    else:
        filled = max(1, min(5, round(clamped * 6 / 100)))
    return f"{'▰' * filled}{'▱' * (6 - filled)} {clamped:2d}%"


def classify_meter_fg(bar: str, default_fg: str = "#82d978") -> str:
    for needle, fg in METER_RULES:
        if needle in bar:
            return fg
    return default_fg


def parse_proc_stat(text: str) -> tuple[int, int] | None:
    for line in text.splitlines():
        if line.startswith("cpu "):
            parts = line.split()[1:]
            if len(parts) < 4:
                return None
            # Only the first 8 columns (user..steal); guest/guest_nice are already in user/nice.
            values = [int(x) for x in parts[:8]]
            total = sum(values)
            idle = values[3] + (values[4] if len(values) > 4 else 0)
            return total, idle
    return None


def compute_cpu_pct(prev: tuple[int, int], curr: tuple[int, int]) -> int:
    total_d = curr[0] - prev[0]
    idle_d = curr[1] - prev[1]
    if total_d <= 0:
        return 0
    return max(0, min(100, round((total_d - idle_d) / total_d * 100)))


def read_proc_stat(path: Path = Path("/proc/stat")) -> tuple[int, int] | None:
    try:
        return parse_proc_stat(path.read_text(encoding="utf-8"))
    except (OSError, ValueError):
        return None


def parse_proc_meminfo(text: str) -> tuple[int, str] | None:
    fields: dict[str, int] = {}
    for line in text.splitlines():
        if ":" not in line:
            continue
        key, rest = line.split(":", 1)
        tokens = rest.split()
        if not tokens:
            continue
        try:
            fields[key.strip()] = int(tokens[0])
        except ValueError:
            continue
    total_kib = fields.get("MemTotal", 0)
    if total_kib <= 0:
        return None
    if "MemAvailable" in fields:
        avail_kib = fields["MemAvailable"]
    else:
        avail_kib = (
            fields.get("MemFree", 0)
            + fields.get("Buffers", 0)
            + fields.get("Cached", 0)
        )
    used_kib = max(0, min(total_kib, total_kib - avail_kib))
    pct = max(0, min(100, round(used_kib / total_kib * 100)))
    kib_per_gib = 1024.0 * 1024.0
    detail = f"{used_kib / kib_per_gib:.1f}/{total_kib / kib_per_gib:.1f}G"
    return pct, detail


def read_proc_meminfo(path: Path = Path("/proc/meminfo")) -> tuple[int, str] | None:
    try:
        return parse_proc_meminfo(path.read_text(encoding="utf-8"))
    except OSError:
        return None


def find_nvidia_smi() -> str | None:
    wsl_path = "/usr/lib/wsl/lib/nvidia-smi"
    if os.path.isfile(wsl_path) and os.access(wsl_path, os.X_OK):
        return wsl_path
    found = shutil.which("nvidia-smi")
    if found and not found.lower().endswith(".exe"):
        return found
    return None


def parse_nvidia_smi_line(line: str) -> tuple[int, str] | None:
    parts = [part.strip() for part in line.strip().split(",")]
    if len(parts) < 3:
        return None
    try:
        gpu_pct = max(0, min(100, round(float(parts[0]))))
        used_mib = max(0.0, float(parts[1]))
        total_mib = float(parts[2])
    except ValueError:
        return None
    if total_mib <= 0.0:
        return None
    detail = f"{used_mib / 1024.0:.1f}/{total_mib / 1024.0:.1f}G"
    return gpu_pct, detail


def read_gpu_once(nvidia_smi: str | None = None, timeout: float = 1.5) -> tuple[int, str] | None:
    binary = nvidia_smi if nvidia_smi is not None else find_nvidia_smi()
    if not binary or binary.lower().endswith(".exe"):
        return None
    try:
        completed = subprocess.run(
            [
                binary,
                "--query-gpu=utilization.gpu,memory.used,memory.total",
                "--format=csv,noheader,nounits",
            ],
            stdin=subprocess.DEVNULL,
            stdout=subprocess.PIPE,
            stderr=subprocess.DEVNULL,
            text=True,
            timeout=timeout,
            check=False,
        )
    except (OSError, subprocess.SubprocessError):
        return None
    if completed.returncode != 0:
        return None
    for line in completed.stdout.splitlines():
        parsed = parse_nvidia_smi_line(line)
        if parsed is not None:
            return parsed
    return None


class GpuStreamReader:
    """Maintains one persistent `nvidia-smi -l` child process on a daemon thread."""

    RESTART_COOLDOWN_SECS = 60.0

    def __init__(self, binary: str | None, loop_seconds: int = 3) -> None:
        self._binary = binary if binary and not binary.lower().endswith(".exe") else None
        self._loop_seconds = max(1, int(loop_seconds))
        self._lock = threading.Lock()
        self._ready = threading.Event()
        self._latest: tuple[int, str] | None = None
        self._proc: subprocess.Popen[str] | None = None
        self._last_spawn_monotonic: float | None = None
        self._stopped = False

    def start(self) -> None:
        self._maybe_spawn(now=time.monotonic(), initial=True)

    def _maybe_spawn(self, now: float, initial: bool = False) -> None:
        if not self._binary:
            return
        with self._lock:
            if self._stopped or self._proc is not None:
                return
            if (
                not initial
                and self._last_spawn_monotonic is not None
                and (now - self._last_spawn_monotonic) < self.RESTART_COOLDOWN_SECS
            ):
                return
            self._last_spawn_monotonic = now
            self._ready.clear()
            try:
                proc = subprocess.Popen(
                    [
                        self._binary,
                        "--query-gpu=utilization.gpu,memory.used,memory.total",
                        "--format=csv,noheader,nounits",
                        "-l",
                        str(self._loop_seconds),
                    ],
                    stdin=subprocess.DEVNULL,
                    stdout=subprocess.PIPE,
                    stderr=subprocess.DEVNULL,
                    text=True,
                    bufsize=1,
                    close_fds=True,
                )
            except OSError:
                self._latest = None
                return
            self._proc = proc
        thread = threading.Thread(
            target=self._reader_loop, args=(proc,), name="nvidia-smi-reader", daemon=True
        )
        thread.start()

    def _reader_loop(self, proc: subprocess.Popen[str]) -> None:
        try:
            stdout = proc.stdout
            if stdout is not None:
                for raw_line in stdout:
                    parsed = parse_nvidia_smi_line(raw_line)
                    with self._lock:
                        if self._stopped:
                            break
                        if parsed is not None:
                            self._latest = parsed
                            self._ready.set()
        except OSError:
            pass
        finally:
            try:
                proc.wait(timeout=0.2)
            except subprocess.SubprocessError:
                pass
            with self._lock:
                if self._proc is proc:
                    self._proc = None
                    self._latest = None
                self._ready.set()

    def latest(self, wait_initial: float = 0.0) -> tuple[int, str] | None:
        if not self._binary:
            return None
        self._maybe_spawn(now=time.monotonic())
        if wait_initial > 0.0:
            self._ready.wait(timeout=wait_initial)
        with self._lock:
            return self._latest

    def close(self) -> None:
        with self._lock:
            self._stopped = True
            proc = self._proc
            self._proc = None
            self._latest = None
            self._ready.set()
        if proc is not None:
            try:
                proc.terminate()
                proc.wait(timeout=0.5)
            except subprocess.TimeoutExpired:
                try:
                    proc.kill()
                    proc.wait(timeout=0.5)
                except OSError:
                    pass
            except OSError:
                pass


def read_c_drive_stats(mount_override: str | None = None) -> tuple[int, str] | None:
    c_mount = (
        mount_override
        if mount_override is not None
        else os.environ.get("HERDR_SYS_C_MOUNT", "/mnt/c")
    )
    if not c_mount:
        return None
    try:
        st = os.statvfs(c_mount)
    except OSError:
        return None
    if st.f_blocks <= 0 or st.f_frsize <= 0:
        return None
    total = st.f_blocks * st.f_frsize
    avail = st.f_bavail * st.f_frsize
    used = max(0, min(total, total - avail))
    pct = max(0, min(100, round(used / total * 100)))
    gib = float(1024**3)
    detail = f"{used / gib:.0f}/{total / gib:.0f}G"
    return pct, detail


def build_tokens(
    cpu_pct: int,
    mem: tuple[int, str] | None,
    gpu: tuple[int, str] | None,
    c_drive: tuple[int, str] | None,
) -> dict[str, str | None]:
    mem_pct, mem_detail = mem if mem is not None else (0, "0.0/0.0G")
    tokens: dict[str, str | None] = {
        "sys_title": "stats",
        "sys_cpu_lbl": "CPU",
        "sys_cpu": format_bar(cpu_pct),
        "sys_mem_lbl": "MEM",
        "sys_mem": format_bar(mem_pct),
        "sys_mem_sub": mem_detail,
    }
    if gpu is not None:
        tokens["sys_gpu_lbl"] = "GPU"
        tokens["sys_gpu"] = format_bar(gpu[0])
        tokens["sys_gpu_sub"] = gpu[1]
    else:
        tokens["sys_gpu_lbl"] = None
        tokens["sys_gpu"] = None
        tokens["sys_gpu_sub"] = None

    if c_drive is not None:
        tokens["sys_c_lbl"] = "C:"
        tokens["sys_c"] = format_bar(c_drive[0])
        tokens["sys_c_sub"] = c_drive[1]
    else:
        tokens["sys_c_lbl"] = None
        tokens["sys_c"] = None
        tokens["sys_c_sub"] = None
    return tokens


def sample_once(cpu_delta_secs: float = 0.12) -> tuple[dict[str, str | None], dict[str, Any]]:
    first_cpu = read_proc_stat()
    if first_cpu is not None and cpu_delta_secs > 0:
        time.sleep(cpu_delta_secs)
    second_cpu = read_proc_stat()
    cpu_pct = (
        compute_cpu_pct(first_cpu, second_cpu)
        if first_cpu is not None and second_cpu is not None
        else 0
    )
    mem = read_proc_meminfo()
    gpu = read_gpu_once()
    c_drive = read_c_drive_stats()
    tokens = build_tokens(cpu_pct, mem, gpu, c_drive)
    summary = {
        "cpu_pct": cpu_pct,
        "mem": {"pct": mem[0], "detail": mem[1]} if mem else None,
        "gpu": {"pct": gpu[0], "detail": gpu[1]} if gpu else None,
        "c_drive": {"pct": c_drive[0], "detail": c_drive[1]} if c_drive else None,
        "tokens": tokens,
    }
    return tokens, summary


class SocketRpcError(Exception):
    """Transport or protocol error talking to the Herdr Unix domain socket."""


def rpc_call(
    socket_path: Path,
    req_id: str,
    method: str,
    params: dict[str, Any],
    timeout: float = 2.0,
) -> dict[str, Any]:
    payload = (
        json.dumps({"id": req_id, "method": method, "params": params}, ensure_ascii=False)
        + "\n"
    ).encode("utf-8")
    try:
        with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as client:
            client.settimeout(timeout)
            client.connect(str(socket_path))
            client.sendall(payload)
            chunks: list[bytes] = []
            while True:
                chunk = client.recv(65536)
                if not chunk:
                    break
                chunks.append(chunk)
                if b"\n" in chunk:
                    break
    except OSError as exc:
        raise SocketRpcError(str(exc)) from exc

    raw = b"".join(chunks).split(b"\n", 1)[0].strip()
    if not raw:
        raise SocketRpcError("empty response from herdr socket")
    try:
        decoded = json.loads(raw.decode("utf-8"))
    except ValueError as exc:
        raise SocketRpcError(f"invalid JSON from herdr socket: {exc}") from exc
    if not isinstance(decoded, dict):
        raise SocketRpcError("non-object JSON response from herdr socket")
    return decoded


class MetadataPublisher:
    """Publishes system-stats tokens to the first accepting workspace with deduping."""

    LIMIT_RETRY_TICKS = 20

    def __init__(self, socket_path: Path) -> None:
        self.socket_path = socket_path
        self.last_workspace_id: str | None = None
        self.last_tokens: dict[str, str | None] | None = None
        self._limit_rejected: dict[str, int] = {}

    def publish(self, tokens: dict[str, str | None], force: bool = False) -> bool:
        if len(tokens) > 16:
            raise ValueError(f"token patch exceeds 16-key limit: {len(tokens)}")

        if force:
            self._limit_rejected.clear()
        else:
            self._limit_rejected = {
                ws_id: ttl - 1
                for ws_id, ttl in self._limit_rejected.items()
                if ttl > 1
            }

        list_resp = rpc_call(self.socket_path, "sys:list", "workspace.list", {})
        if "error" in list_resp:
            err = list_resp["error"]
            msg = err.get("message", "workspace.list failed") if isinstance(err, dict) else str(err)
            raise SocketRpcError(msg)

        result = list_resp.get("result")
        workspaces = result.get("workspaces") if isinstance(result, dict) else None
        if not isinstance(workspaces, list):
            raise SocketRpcError("workspace.list returned no workspaces list")

        workspace_ids = [
            ws["workspace_id"]
            for ws in workspaces
            if isinstance(ws, dict) and isinstance(ws.get("workspace_id"), str)
        ]
        if not workspace_ids:
            return False

        candidates = [ws_id for ws_id in workspace_ids if ws_id not in self._limit_rejected]
        if not candidates:
            self._limit_rejected.clear()
            candidates = workspace_ids

        if (
            not force
            and self.last_workspace_id == candidates[0]
            and self.last_tokens == tokens
        ):
            return False

        chosen_id: str | None = None
        for ws_id in candidates:
            if (
                not force
                and self.last_workspace_id == ws_id
                and self.last_tokens == tokens
            ):
                return False
            report_resp = rpc_call(
                self.socket_path,
                "sys:report",
                "workspace.report_metadata",
                {
                    "workspace_id": ws_id,
                    "source": METADATA_SOURCE,
                    "tokens": tokens,
                },
            )
            if "error" not in report_resp:
                chosen_id = ws_id
                break
            err = report_resp.get("error")
            code = err.get("code") if isinstance(err, dict) else None
            if code == "metadata_token_limit":
                self._limit_rejected[ws_id] = self.LIMIT_RETRY_TICKS
                continue
            if code == "workspace_not_found":
                continue
            msg = err.get("message", "workspace.report_metadata failed") if isinstance(err, dict) else str(err)
            raise SocketRpcError(msg)

        if chosen_id is None:
            return False

        prev_id = self.last_workspace_id
        if prev_id is not None and prev_id != chosen_id:
            cleanup = {key: None for key in ALL_TOKEN_KEYS}
            try:
                rpc_call(
                    self.socket_path,
                    "sys:cleanup",
                    "workspace.report_metadata",
                    {
                        "workspace_id": prev_id,
                        "source": METADATA_SOURCE,
                        "tokens": cleanup,
                    },
                )
            except SocketRpcError:
                pass

        self.last_workspace_id = chosen_id
        self.last_tokens = dict(tokens)
        return True


_ASSIGN_RE = re.compile(r"^(\s*)([A-Za-z0-9_-]+)\s*=(.*)$")


def _strip_toml_comment(line: str) -> str:
    in_basic = False
    in_literal = False
    escaped = False
    for idx, ch in enumerate(line):
        if escaped:
            escaped = False
            continue
        if in_basic:
            if ch == "\\":
                escaped = True
            elif ch == '"':
                in_basic = False
            continue
        if in_literal:
            if ch == "'":
                in_literal = False
            continue
        if ch == '"':
            in_basic = True
        elif ch == "'":
            in_literal = True
        elif ch == "#":
            return line[:idx]
    return line


def _is_toml_table_header(line: str) -> str | None:
    stripped = _strip_toml_comment(line).strip()
    if len(stripped) >= 3 and stripped.startswith("[") and stripped.endswith("]"):
        return stripped
    return None


def _consume_toml_statement(lines: list[str], start: int, limit: int) -> tuple[str | None, int]:
    line = lines[start]
    stripped = line.strip()
    if not stripped or stripped.startswith("#"):
        return None, start + 1
    match = _ASSIGN_RE.match(line)
    if not match:
        return None, start + 1
    key = match.group(2)
    rhs_offset = line.index("=") + 1

    depth = 0
    in_basic = False
    in_multi_basic = False
    in_literal = False
    in_multi_literal = False
    escaped = False

    cur = start
    while cur < limit:
        segment = lines[cur][rhs_offset:] if cur == start else lines[cur]
        idx = 0
        length = len(segment)
        while idx < length:
            if in_multi_basic:
                if escaped:
                    escaped = False
                    idx += 1
                elif segment[idx] == "\\":
                    escaped = True
                    idx += 1
                elif segment.startswith('"""', idx):
                    in_multi_basic = False
                    idx += 3
                else:
                    idx += 1
                continue
            if in_basic:
                if escaped:
                    escaped = False
                elif segment[idx] == "\\":
                    escaped = True
                elif segment[idx] == '"':
                    in_basic = False
                idx += 1
                continue
            if in_multi_literal:
                if segment.startswith("'''", idx):
                    in_multi_literal = False
                    idx += 3
                else:
                    idx += 1
                continue
            if in_literal:
                if segment[idx] == "'":
                    in_literal = False
                idx += 1
                continue

            if segment.startswith('"""', idx):
                in_multi_basic = True
                idx += 3
            elif segment[idx] == '"':
                in_basic = True
                idx += 1
            elif segment.startswith("'''", idx):
                in_multi_literal = True
                idx += 3
            elif segment[idx] == "'":
                in_literal = True
                idx += 1
            elif segment[idx] == "#":
                break
            elif segment[idx] in "[{":
                depth += 1
                idx += 1
            elif segment[idx] in "]}":
                depth = max(0, depth - 1)
                idx += 1
            else:
                idx += 1

        cur += 1
        if depth == 0 and not in_multi_basic and not in_multi_literal:
            break

    return key, cur


def configure_toml_text(existing: str) -> str:
    lines = existing.splitlines(keepends=True)
    if lines and not lines[-1].endswith("\n"):
        lines[-1] = lines[-1] + "\n"

    section_start: int | None = None
    section_end = len(lines)
    first_subtable: int | None = None

    idx = 0
    while idx < len(lines):
        header = _is_toml_table_header(lines[idx])
        if header is not None:
            if header == "[ui.sidebar.agents]":
                section_start = idx
                idx += 1
                while idx < len(lines):
                    if _is_toml_table_header(lines[idx]) is not None:
                        section_end = idx
                        break
                    _, idx = _consume_toml_statement(lines, idx, len(lines))
                break
            if first_subtable is None and header.startswith("[ui.sidebar.agents."):
                first_subtable = idx
            idx += 1
        else:
            _, idx = _consume_toml_statement(lines, idx, len(lines))

    if section_start is None:
        block = [
            "[ui.sidebar.agents]\n",
            f"{FOOTER_SUB_LINE}\n",
            f"{FOOTER_SUB_ACTION_LINE}\n",
        ]
        if first_subtable is not None:
            prefix = lines[:first_subtable]
            if prefix and prefix[-1].strip():
                prefix.append("\n")
            updated_lines = prefix + block + ["\n"] + lines[first_subtable:]
        else:
            updated_lines = list(lines)
            if updated_lines and updated_lines[-1].strip():
                updated_lines.append("\n")
            updated_lines.extend(block)
        updated = "".join(updated_lines)
    else:
        body: list[str] = []
        found_sub = False
        found_action = False
        cur = section_start + 1
        while cur < section_end:
            key, nxt = _consume_toml_statement(lines, cur, section_end)
            if key == "footer_sub":
                if not found_sub:
                    body.append(f"{FOOTER_SUB_LINE}\n")
                    found_sub = True
            elif key == "footer_sub_plugin_action":
                if not found_action:
                    body.append(f"{FOOTER_SUB_ACTION_LINE}\n")
                    found_action = True
            else:
                body.extend(lines[cur:nxt])
            cur = nxt

        trailing_blanks: list[str] = []
        while body and not body[-1].strip():
            trailing_blanks.append(body.pop())
        trailing_blanks.reverse()

        if not found_sub:
            body.append(f"{FOOTER_SUB_LINE}\n")
        if not found_action:
            body.append(f"{FOOTER_SUB_ACTION_LINE}\n")
        body.extend(trailing_blanks)

        updated = "".join(
            lines[: section_start + 1] + body + lines[section_end:]
        )

    try:
        import tomllib

        tomllib.loads(updated)
    except ImportError:
        pass
    return updated


def try_acquire_watch_lock(lock_path: Path) -> Any | None:
    lock_path.parent.mkdir(parents=True, exist_ok=True)
    handle = open(lock_path, "a+", encoding="utf-8")
    try:
        fcntl.flock(handle.fileno(), fcntl.LOCK_EX | fcntl.LOCK_NB)
    except BlockingIOError:
        handle.close()
        return None
    return handle


def watcher_is_running(lock_path: Path) -> bool:
    handle = try_acquire_watch_lock(lock_path)
    if handle is None:
        return True
    try:
        fcntl.flock(handle.fileno(), fcntl.LOCK_UN)
    finally:
        handle.close()
    return False


def cmd_startup(_args: argparse.Namespace) -> int:
    state_dir = default_state_dir()
    save_socket_env(state_dir)
    tokens, _ = sample_once(cpu_delta_secs=0.12)
    publisher = MetadataPublisher(resolve_socket_path(state_dir))
    try:
        publisher.publish(tokens, force=True)
    except SocketRpcError:
        pass

    lock_path = state_dir / "watch.lock"
    if not watcher_is_running(lock_path):
        subprocess.Popen(
            [sys.executable, str(Path(__file__).resolve()), "watch"],
            stdin=subprocess.DEVNULL,
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
            close_fds=True,
            start_new_session=True,
        )
    return 0


def cmd_once(args: argparse.Namespace) -> int:
    tokens, summary = sample_once(cpu_delta_secs=0.12)
    if args.json:
        print(json.dumps(summary, ensure_ascii=False, indent=2))
    if not args.no_publish:
        publisher = MetadataPublisher(resolve_socket_path())
        try:
            publisher.publish(tokens, force=bool(args.force))
        except SocketRpcError:
            pass
    return 0


def cmd_watch(args: argparse.Namespace) -> int:
    interval = max(0.5, float(args.interval))
    state_dir = default_state_dir()
    lock_handle = try_acquire_watch_lock(state_dir / "watch.lock")
    if lock_handle is None:
        return 0

    stop_event = threading.Event()

    def _handle_signal(_signum: int, _frame: Any) -> None:
        stop_event.set()

    signal.signal(signal.SIGTERM, _handle_signal)
    signal.signal(signal.SIGINT, _handle_signal)

    gpu_reader = GpuStreamReader(find_nvidia_smi(), loop_seconds=max(1, round(interval)))
    gpu_reader.start()
    consecutive_failures = 0
    prev_cpu = read_proc_stat()
    if prev_cpu is not None:
        stop_event.wait(timeout=0.12)
    first_tick = True
    publisher = MetadataPublisher(resolve_socket_path(state_dir))

    try:
        while not stop_event.is_set():
            publisher.socket_path = resolve_socket_path(state_dir)
            curr_cpu = read_proc_stat()
            cpu_pct = (
                compute_cpu_pct(prev_cpu, curr_cpu)
                if prev_cpu is not None and curr_cpu is not None
                else 0
            )
            prev_cpu = curr_cpu
            mem = read_proc_meminfo()
            gpu = gpu_reader.latest(wait_initial=0.4 if first_tick else 0.0)
            first_tick = False
            c_drive = read_c_drive_stats()
            tokens = build_tokens(cpu_pct, mem, gpu, c_drive)

            try:
                publisher.publish(tokens, force=False)
                consecutive_failures = 0
            except SocketRpcError:
                consecutive_failures += 1
                if consecutive_failures >= 6:
                    break

            stop_event.wait(timeout=interval)
    finally:
        gpu_reader.close()
        try:
            fcntl.flock(lock_handle.fileno(), fcntl.LOCK_UN)
        except OSError:
            pass
        lock_handle.close()
    return 0


def cmd_configure(args: argparse.Namespace) -> int:
    config_path = Path(args.config) if args.config else default_config_path()
    if args.print_snippet or (not args.check and not args.apply):
        print(f"[ui.sidebar.agents]\n{FOOTER_SUB_LINE}\n{FOOTER_SUB_ACTION_LINE}")
        return 0

    existing = config_path.read_text(encoding="utf-8") if config_path.exists() else ""
    updated = configure_toml_text(existing)
    if args.check:
        return 0 if existing == updated else 1
    if existing != updated:
        atomic_write_text(config_path, updated)
    return 0


def build_arg_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(
        prog="system_stats.py",
        description="Lightweight system metrics publisher for Herdr footer_sub.",
    )
    sub = parser.add_subparsers(dest="subcommand", required=True)

    sub.add_parser("startup", help="Publish once and ensure background watcher is running.")

    watch_p = sub.add_parser("watch", help="Run the 3s system stats watcher loop.")
    watch_p.add_argument("--interval", type=float, default=3.0)

    once_p = sub.add_parser("once", help="Sample once and optionally publish.")
    once_p.add_argument("--force", action="store_true")
    once_p.add_argument("--json", action="store_true")
    once_p.add_argument("--no-publish", action="store_true")

    cfg_p = sub.add_parser("configure", help="Print, check, or apply footer_sub TOML config.")
    mode = cfg_p.add_mutually_exclusive_group()
    mode.add_argument("--check", action="store_true")
    mode.add_argument("--apply", action="store_true")
    mode.add_argument("--print", dest="print_snippet", action="store_true")
    cfg_p.add_argument("--config", type=str, default=None)

    return parser


def main(argv: list[str] | None = None) -> int:
    parser = build_arg_parser()
    args = parser.parse_args(argv)
    if args.subcommand == "startup":
        return cmd_startup(args)
    if args.subcommand == "watch":
        return cmd_watch(args)
    if args.subcommand == "once":
        return cmd_once(args)
    if args.subcommand == "configure":
        return cmd_configure(args)
    return 1


if __name__ == "__main__":
    raise SystemExit(main())
