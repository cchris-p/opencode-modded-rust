#!/usr/bin/env bash
# measure-startup-tti.sh - reproducible PERF-001 time-to-interactive-prompt
# harness for ORT.
#
# Runs the built `opencode-modded-rust tui` under a PTY inside an isolated
# HOME/XDG tree, waits for the `STARTUP event=input_ready` marker in tui.log,
# and reports wall-clock TTI plus the startup phase breakdown. It fails loudly
# when required markers (input_ready, and send_accepted with --submit) or the
# server STARTUP_SERVER line are missing.
#
# Options:
#   --runs N            number of measured launches (default: 5)
#   --json              emit a JSON object instead of TSV
#   --workspace DIR     workspace directory used for each launch (default: an
#                       isolated temp workspace)
#   --continue          pass `--continue` to the TUI launch
#   --submit            start the deterministic mock provider, type a prompt
#                       after input_ready, and measure send_accepted
#   --mode warm|cold    warm reuses one isolated HOME/DB across runs; cold
#                       provisions a fresh HOME/DB per run (default: warm)
#   --bin PATH          product binary (default: $ORT_TTI_BIN, else freshly
#                       built debug binary, else release binary)
#   --timeout SECS      per-marker wait timeout (default: 15)
#   --keep              keep the isolated temp tree for inspection
#   --self-test         validate marker parsing/summary helpers and exit
#
# The launch environment is scrubbed to HOME/XDG/PATH/TMPDIR/TERM plus the
# marker switches, so the operator's DB, config, and provider pins can never
# leak into measurements.

set -euo pipefail

TTI_REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
export TTI_REPO

exec python3 - "$@" <<'PY'
import errno
import fcntl
import json
import math
import os
import pty
import re
import select
import shutil
import signal
import struct
import subprocess
import sys
import tempfile
import termios
import time

REPO = os.environ["TTI_REPO"]
IS_MAC = sys.platform == "darwin"
IS_LINUX = sys.platform.startswith("linux")


def fail(message):
    sys.stderr.write(f"measure-startup-tti: FAIL: {message}\n")
    raise SystemExit(1)


def usage_error(message):
    sys.stderr.write(f"measure-startup-tti: {message}\n")
    raise SystemExit(2)


def parse_args(argv):
    opts = {
        "runs": 5,
        "json": False,
        "workspace": None,
        "continue": False,
        "submit": False,
        "mode": "warm",
        "bin": None,
        "timeout": 15.0,
        "keep": False,
        "self_test": False,
    }
    i = 0
    while i < len(argv):
        arg = argv[i]
        if arg == "--runs":
            i += 1
            if i >= len(argv):
                usage_error("--runs requires a value")
            try:
                opts["runs"] = int(argv[i])
            except ValueError:
                usage_error("--runs must be a positive integer")
            if opts["runs"] < 1:
                usage_error("--runs must be a positive integer")
        elif arg == "--json":
            opts["json"] = True
        elif arg == "--workspace":
            i += 1
            if i >= len(argv):
                usage_error("--workspace requires a directory")
            opts["workspace"] = os.path.abspath(argv[i])
        elif arg == "--continue":
            opts["continue"] = True
        elif arg == "--submit":
            opts["submit"] = True
        elif arg == "--mode":
            i += 1
            if i >= len(argv):
                usage_error("--mode requires warm or cold")
            if argv[i] not in ("warm", "cold"):
                usage_error("--mode must be warm or cold")
            opts["mode"] = argv[i]
        elif arg == "--bin":
            i += 1
            if i >= len(argv):
                usage_error("--bin requires a path")
            opts["bin"] = os.path.abspath(argv[i])
        elif arg == "--timeout":
            i += 1
            if i >= len(argv):
                usage_error("--timeout requires seconds")
            try:
                opts["timeout"] = float(argv[i])
            except ValueError:
                usage_error("--timeout must be a number")
            if opts["timeout"] <= 0:
                usage_error("--timeout must be positive")
        elif arg == "--keep":
            opts["keep"] = True
        elif arg == "--self-test":
            opts["self_test"] = True
        elif arg in ("-h", "--help"):
            print("usage: measure-startup-tti.sh [--runs N] [--json] [--workspace DIR] [--continue] [--submit] [--mode warm|cold] [--bin PATH] [--timeout SECS] [--keep] [--self-test]")
            raise SystemExit(0)
        else:
            usage_error(f"unknown option: {arg}")
        i += 1
    return opts


def resolve_bin(opts):
    candidates = []
    if opts["bin"]:
        candidates.append(opts["bin"])
    if os.environ.get("ORT_TTI_BIN"):
        candidates.append(os.environ["ORT_TTI_BIN"])
    if os.environ.get("QA_BIN"):
        candidates.append(os.environ["QA_BIN"])
    candidates.append(os.path.join(REPO, "target", "debug", "opencode-modded-rust"))
    candidates.append(os.path.join(REPO, "target", "release", "opencode-modded-rust"))
    for candidate in candidates:
        if candidate and os.path.isfile(candidate) and os.access(candidate, os.X_OK):
            return os.path.abspath(candidate)
    fail("no executable binary found; build it or pass --bin PATH")


def prepare_isolated(root, submit_base_url):
    home = os.path.join(root, "home")
    config_dir = os.path.join(home, ".config")
    data_dir = os.path.join(home, ".local", "share")
    cache_dir = os.path.join(home, ".cache")
    state_dir = os.path.join(home, ".local", "state")
    tmp_dir = os.path.join(root, "tmp")
    for path in (home, config_dir, data_dir, cache_dir, state_dir, tmp_dir):
        os.makedirs(path, exist_ok=True)
    if IS_MAC:
        db_dir = os.path.join(home, "Library", "Application Support", "opencode-ort")
        trace_dir = os.path.join(home, "Library", "Application Support", "opencode", "traces")
    elif IS_LINUX:
        db_dir = os.path.join(home, ".local", "share", "opencode-ort")
        trace_dir = os.path.join(home, ".local", "share", "opencode", "traces")
    else:
        fail("unsupported platform for isolated storage paths")
    os.makedirs(db_dir, exist_ok=True)
    db_path = os.path.join(db_dir, "opencode.db")
    if not os.path.exists(db_path):
        open(db_path, "wb").close()
    os.makedirs(trace_dir, exist_ok=True)

    if submit_base_url:
        cfg = {
            "model": "mock/mock-model",
            "provider": {
                "mock": {
                    "name": "QA Mock",
                    "npm": "@ai-sdk/openai-compatible",
                    "api_key": "qa-mock-key",
                    "base_url": submit_base_url,
                    "models": {
                        "mock-model": {
                            "name": "QA Mock Model",
                            "limit": {"context": 131072, "output": 8192},
                        }
                    },
                }
            },
        }
        cfg_text = json.dumps(cfg, indent=2) + "\n"
        cfg_paths = [os.path.join(config_dir, "opencode", "opencode.json")]
        if IS_MAC:
            cfg_paths.append(os.path.join(home, "Library", "Application Support", "opencode", "opencode.json"))
        for cfg_path in cfg_paths:
            os.makedirs(os.path.dirname(cfg_path), exist_ok=True)
            with open(cfg_path, "w") as handle:
                handle.write(cfg_text)

    return {
        "root": root,
        "home": home,
        "config_dir": config_dir,
        "data_dir": data_dir,
        "cache_dir": cache_dir,
        "state_dir": state_dir,
        "tmp_dir": tmp_dir,
        "db_path": db_path,
        "trace_dir": trace_dir,
        "tui_log": os.path.join(trace_dir, "tui.log"),
        "server_log": os.path.join(trace_dir, "server.log"),
    }


def start_mock(base_tmp):
    mock_log = os.path.join(base_tmp, "mock.jsonl")
    env = os.environ.copy()
    env["MOCK_SCENARIO"] = "text"
    env["MOCK_PORT"] = "0"
    env["MOCK_LOG"] = mock_log
    proc = subprocess.Popen(
        [sys.executable, os.path.join(REPO, "scripts", "qa", "mock-openai-server.py")],
        env=env,
        stdout=subprocess.PIPE,
        stderr=subprocess.DEVNULL,
        text=True,
    )
    port = None
    deadline = time.monotonic() + 10.0
    while time.monotonic() < deadline:
        line = proc.stdout.readline()
        if not line:
            break
        match = re.match(r"^MOCK_PORT=(\d+)", line.strip())
        if match:
            port = int(match.group(1))
            break
    if port is None:
        proc.terminate()
        fail("mock provider failed to start")
    return proc, f"http://127.0.0.1:{port}/v1"


def child_env(isolated, mode):
    env = {
        "HOME": isolated["home"],
        "PATH": os.environ.get("PATH", "/usr/bin:/bin"),
        "XDG_CONFIG_HOME": isolated["config_dir"],
        "XDG_DATA_HOME": isolated["data_dir"],
        "XDG_CACHE_HOME": isolated["cache_dir"],
        "XDG_STATE_HOME": isolated["state_dir"],
        "TMPDIR": isolated["tmp_dir"],
        "TERM": "xterm-256color",
        "LANG": os.environ.get("LANG", "en_US.UTF-8"),
        "LC_ALL": os.environ.get("LC_ALL", "en_US.UTF-8"),
        "OPENCODE_STARTUP_TRACE": "1",
        "OPENCODE_STARTUP_SERVER_MODE": mode,
    }
    return env


MARKER_RE = re.compile(r"\bSTARTUP\s+(.*)$")
SERVER_MARKER_RE = re.compile(r"\bSTARTUP_SERVER\s+(.*)$")
KV_RE = re.compile(r'([A-Za-z_][A-Za-z0-9_]*)=("(?:[^"\\]|\\.)*"|\S+)')


def parse_kv(text):
    fields = {}
    for match in KV_RE.finditer(text):
        key = match.group(1)
        raw = match.group(2)
        if raw.startswith('"'):
            try:
                value = json.loads(raw)
            except json.JSONDecodeError:
                value = raw.strip('"')
        else:
            value = raw
        fields[key] = value
    return fields


def parse_phases(raw):
    phases = {}
    if not raw:
        return phases
    for item in raw.split(","):
        if "=" not in item:
            continue
        name, value = item.split("=", 1)
        try:
            phases[name] = float(value)
        except ValueError:
            pass
    return phases


def find_marker(path, event):
    try:
        with open(path, "r", errors="replace") as handle:
            contents = handle.read()
    except OSError:
        return None
    found = None
    for line in contents.splitlines():
        match = MARKER_RE.search(line)
        if not match:
            continue
        fields = parse_kv(match.group(1))
        if fields.get("event") == event:
            found = fields
    return found


def find_server_marker(path):
    try:
        with open(path, "r", errors="replace") as handle:
            contents = handle.read()
    except OSError:
        return None
    found = None
    for line in contents.splitlines():
        match = SERVER_MARKER_RE.search(line)
        if not match:
            continue
        found = parse_kv(match.group(1))
    return found


def read_tail(path, limit=4000):
    try:
        with open(path, "rb") as handle:
            data = handle.read()
        text = data.decode("utf-8", "replace")
        return text[-limit:]
    except OSError:
        return ""


def drain_pty(fd):
    while True:
        try:
            ready, _, _ = select.select([fd], [], [], 0)
        except (OSError, ValueError):
            return
        if not ready:
            return
        try:
            if not os.read(fd, 65536):
                return
        except OSError:
            return


def terminate_group(pid, fd):
    t0 = time.monotonic()
    try:
        os.killpg(pid, signal.SIGTERM)
    except OSError as exc:
        if os.environ.get("TTI_DEBUG"):
            sys.stderr.write(f"debug: killpg TERM failed: {exc}\n")
        try:
            os.kill(pid, signal.SIGTERM)
        except OSError as exc2:
            if os.environ.get("TTI_DEBUG"):
                sys.stderr.write(f"debug: kill TERM failed: {exc2}\n")
    deadline = t0 + 2.0
    while time.monotonic() < deadline:
        drain_pty(fd)
        try:
            done, _ = os.waitpid(pid, os.WNOHANG)
            if done == pid:
                if os.environ.get("TTI_DEBUG"):
                    sys.stderr.write(f"debug: TERM reaped in {time.monotonic()-t0:.3f}s\n")
                return
        except ChildProcessError:
            if os.environ.get("TTI_DEBUG"):
                sys.stderr.write(f"debug: TERM ECHILD in {time.monotonic()-t0:.3f}s\n")
            return
        time.sleep(0.02)
    if os.environ.get("TTI_DEBUG"):
        sys.stderr.write(f"debug: TERM wait expired {time.monotonic()-t0:.3f}s; sending KILL\n")
    try:
        os.killpg(pid, signal.SIGKILL)
    except OSError:
        try:
            os.kill(pid, signal.SIGKILL)
        except OSError:
            pass
    hard_deadline = time.monotonic() + 2.0
    while time.monotonic() < hard_deadline:
        drain_pty(fd)
        try:
            done, _ = os.waitpid(pid, os.WNOHANG)
            if done == pid:
                if os.environ.get("TTI_DEBUG"):
                    sys.stderr.write(f"debug: KILL reaped in {time.monotonic()-t0:.3f}s\n")
                return
        except ChildProcessError:
            if os.environ.get("TTI_DEBUG"):
                sys.stderr.write(f"debug: KILL ECHILD in {time.monotonic()-t0:.3f}s\n")
            return
        time.sleep(0.02)
    if os.environ.get("TTI_DEBUG"):
        sys.stderr.write(f"debug: KILL wait expired {time.monotonic()-t0:.3f}s\n")


def run_once(binary, opts, isolated, run_index):
    for path in (isolated["tui_log"], isolated["server_log"]):
        try:
            os.remove(path)
        except FileNotFoundError:
            pass

    workspace = opts["workspace"] or os.path.join(isolated["root"], "workspace")
    os.makedirs(workspace, exist_ok=True)
    argv = [binary, "tui"]
    if opts["continue"]:
        argv.append("--continue")
    env = child_env(isolated, opts["mode"])

    pid, fd = pty.fork()
    if pid == 0:
        try:
            os.chdir(workspace)
            winsz = struct.pack("HHHH", 40, 120, 0, 0)
            fcntl.ioctl(0, termios.TIOCSWINSZ, winsz)
            os.execve(binary, argv, env)
        except BaseException as exc:
            sys.stderr.write(f"exec failed: {exc}\n")
            os._exit(127)

    # Parent: set window size as well and drain output without blocking.
    try:
        fcntl.ioctl(fd, termios.TIOCSWINSZ, struct.pack("HHHH", 40, 120, 0, 0))
    except OSError:
        pass
    os.set_blocking(fd, False)

    started = time.monotonic()
    deadline = started + opts["timeout"]
    output = bytearray()
    input_ready = None
    send_accepted = None
    submitted = False
    failure = None

    try:
        while True:
            now = time.monotonic()
            if now > deadline:
                if input_ready is None:
                    failure = "timed out waiting for input_ready marker"
                elif submitted and send_accepted is None:
                    failure = "timed out waiting for send_accepted marker"
                else:
                    failure = "timed out waiting for STARTUP_SERVER marker"
                break
            ready, _, _ = select.select([fd], [], [], 0.01)
            if ready:
                try:
                    chunk = os.read(fd, 65536)
                    if chunk and len(output) < 65536:
                        output.extend(chunk[: 65536 - len(output)])
                except OSError as exc:
                    if exc.errno not in (errno.EAGAIN, errno.EIO):
                        pass

            if input_ready is None:
                marker = find_marker(isolated["tui_log"], "input_ready")
                if marker:
                    input_ready = {
                        "wall_ms": (time.monotonic() - started) * 1000.0,
                        "marker": marker,
                    }
                    if opts["submit"]:
                        prompt = b"tti probe prompt\r"
                        offset = 0
                        while offset < len(prompt):
                            try:
                                written = os.write(fd, prompt[offset:])
                                offset += written
                            except BlockingIOError:
                                break
                        submitted = True

            if opts["submit"] and submitted and send_accepted is None:
                marker = find_marker(isolated["tui_log"], "send_accepted")
                if marker:
                    send_accepted = {
                        "wall_ms": (time.monotonic() - started) * 1000.0,
                        "marker": marker,
                    }

            primary_ready = input_ready is not None and (
                not opts["submit"] or send_accepted is not None
            )
            server_seen = find_server_marker(isolated["server_log"]) is not None
            if primary_ready and server_seen:
                break

            try:
                done, status = os.waitpid(pid, os.WNOHANG)
            except ChildProcessError:
                done, status = pid, 0
            if done == pid:
                if input_ready is None:
                    failure = "process exited before input_ready marker"
                elif submitted and send_accepted is None:
                    failure = "process exited before send_accepted marker"
                elif not server_seen:
                    failure = "process exited before STARTUP_SERVER marker"
                else:
                    break
                break

            if os.environ.get("TTI_DEBUG") and int(time.monotonic() * 100) % 50 == 0:
                sys.stderr.write(f"debug: waiting run {run_index} elapsed={(time.monotonic()-started):.3f}s\n")
                sys.stderr.flush()

            time.sleep(0.002)
    finally:
        terminate_group(pid, fd)
        try:
            os.close(fd)
        except OSError:
            pass

    if failure:
        details = [
            failure,
            f"tui.log: {read_tail(isolated['tui_log'])}",
            f"server.log: {read_tail(isolated['server_log'])}",
            f"pty output: {output.decode('utf-8', 'replace')[-2000:]}",
        ]
        fail(f"run {run_index}: " + "\n---\n".join(details))

    marker = input_ready["marker"]
    phases = parse_phases(marker.get("phases", ""))
    server_marker = find_server_marker(isolated["server_log"])
    if not server_marker:
        fail(
            f"run {run_index}: missing STARTUP_SERVER marker in server.log\n"
            f"server.log: {read_tail(isolated['server_log'])}"
        )
    server_phases = parse_phases(server_marker.get("phases", ""))
    try:
        server_total = float(server_marker.get("total_to_listener_ms", "nan"))
    except ValueError:
        server_total = float("nan")

    result = {
        "run": run_index,
        "wall_ms": round(input_ready["wall_ms"], 3),
        "input_ready_ms": round(float(marker.get("elapsed_ms", "nan")), 3),
        "mode": opts["mode"],
        "server": marker.get("server"),
        "host": marker.get("host"),
        "build": marker.get("build"),
        "commit": marker.get("commit"),
        "workspace": marker.get("workspace"),
        "phases": phases,
        "server_total_to_listener_ms": round(server_total, 3),
        "server_phases": server_phases,
    }
    if send_accepted:
        smarker = send_accepted["marker"]
        result["send_wall_ms"] = round(send_accepted["wall_ms"], 3)
        result["send_accepted_ms"] = round(float(smarker.get("elapsed_ms", "nan")), 3)
        result["send_phases"] = parse_phases(smarker.get("phases", ""))
    return result


def percentile(values, p):
    if not values:
        return None
    ordered = sorted(values)
    if len(ordered) == 1:
        return ordered[0]
    pos = (len(ordered) - 1) * (p / 100.0)
    lo = int(math.floor(pos))
    hi = int(math.ceil(pos))
    if lo == hi:
        return ordered[lo]
    return ordered[lo] + (ordered[hi] - ordered[lo]) * (pos - lo)


def summarize(results):
    wall = [r["wall_ms"] for r in results]
    marker = [r["input_ready_ms"] for r in results]
    send_wall = [r["send_wall_ms"] for r in results if "send_wall_ms" in r]
    send_marker = [r["send_accepted_ms"] for r in results if "send_accepted_ms" in r]
    server_total = [r["server_total_to_listener_ms"] for r in results]
    phase_names = sorted({name for r in results for name in r["phases"]})
    phase_summary = {}
    for name in phase_names:
        values = [r["phases"][name] for r in results if name in r["phases"]]
        phase_summary[name] = {
            "p50": round(percentile(values, 50), 3),
            "p95": round(percentile(values, 95), 3),
        }
    summary = {
        "runs": len(results),
        "wall_p50_ms": round(percentile(wall, 50), 3),
        "wall_p95_ms": round(percentile(wall, 95), 3),
        "input_ready_p50_ms": round(percentile(marker, 50), 3),
        "input_ready_p95_ms": round(percentile(marker, 95), 3),
        "server_total_p50_ms": round(percentile(server_total, 50), 3),
        "server_total_p95_ms": round(percentile(server_total, 95), 3),
        "phases": phase_summary,
    }
    if send_wall:
        summary["send_wall_p50_ms"] = round(percentile(send_wall, 50), 3)
        summary["send_wall_p95_ms"] = round(percentile(send_wall, 95), 3)
        summary["send_accepted_p50_ms"] = round(percentile(send_marker, 50), 3)
        summary["send_accepted_p95_ms"] = round(percentile(send_marker, 95), 3)
    return summary


def self_test():
    sample = 'STARTUP event=input_ready build=0.1.29 commit=abc host=two host workspace="/tmp/a b" server=warm pid=42 elapsed_ms=123.456 phases=cli_entry=0.000,input_ready=123.456'
    match = MARKER_RE.search(sample)
    assert match, "marker regex must match"
    fields = parse_kv(match.group(1))
    assert fields["event"] == "input_ready", fields
    assert fields["workspace"] == "/tmp/a b", fields
    assert fields["elapsed_ms"] == "123.456", fields
    phases = parse_phases(fields["phases"])
    assert phases == {"cli_entry": 0.0, "input_ready": 123.456}, phases
    fd, path = tempfile.mkstemp(prefix="ort-tti-self-test-")
    try:
        with os.fdopen(fd, "w") as handle:
            handle.write(sample + "\n")
        assert find_marker(path, "input_ready")["event"] == "input_ready"
        assert find_marker(path, "send_accepted") is None
    finally:
        os.remove(path)
    assert percentile([1.0, 2.0, 3.0], 50) == 2.0
    summary = summarize([{
        "wall_ms": 10.0,
        "input_ready_ms": 9.0,
        "server_total_to_listener_ms": 5.0,
        "phases": {"input_ready": 9.0},
    }])
    assert summary["wall_p50_ms"] == 10.0 and summary["runs"] == 1
    print("measure-startup-tti self-test OK")


def main():
    opts = parse_args(sys.argv[1:])
    if opts["self_test"]:
        self_test()
        return
    binary = resolve_bin(opts)
    if opts["workspace"] and not os.path.isdir(opts["workspace"]):
        fail(f"workspace does not exist: {opts['workspace']}")

    base_tmp = tempfile.mkdtemp(prefix="ort-tti-", dir=os.environ.get("TMPDIR") or None)
    mock_proc = None
    results = []
    try:
        submit_base_url = None
        if opts["submit"]:
            mock_proc, submit_base_url = start_mock(base_tmp)

        if opts["mode"] == "warm":
            isolated = prepare_isolated(os.path.join(base_tmp, "warm"), submit_base_url)
            for index in range(1, opts["runs"] + 1):
                results.append(run_once(binary, opts, isolated, index))
        else:
            for index in range(1, opts["runs"] + 1):
                isolated = prepare_isolated(
                    os.path.join(base_tmp, f"cold-{index}"), submit_base_url
                )
                results.append(run_once(binary, opts, isolated, index))
    finally:
        if mock_proc is not None:
            mock_proc.terminate()
            try:
                mock_proc.wait(timeout=2)
            except subprocess.TimeoutExpired:
                mock_proc.kill()
                mock_proc.wait()
        if opts["keep"]:
            sys.stderr.write(f"measure-startup-tti: kept temp tree {base_tmp}\n")
        else:
            shutil.rmtree(base_tmp, ignore_errors=True)

    summary = summarize(results)
    if opts["json"]:
        print(json.dumps({
            "binary": binary,
            "mode": opts["mode"],
            "submit": opts["submit"],
            "continue": opts["continue"],
            "runs": results,
            "summary": summary,
        }, indent=2))
    else:
        print("run\twall_ms\tinput_ready_ms\tsend_wall_ms\tsend_accepted_ms\tmode\tserver\thost\tbuild\tcommit\tphases")
        for result in results:
            print("\t".join([
                str(result["run"]),
                f"{result['wall_ms']:.1f}",
                f"{result['input_ready_ms']:.1f}",
                f"{result.get('send_wall_ms', 0.0):.1f}",
                f"{result.get('send_accepted_ms', 0.0):.1f}",
                str(result["mode"]),
                str(result["server"]),
                str(result["host"]),
                str(result["build"]),
                str(result["commit"]),
                ",".join(f"{key}={value:.1f}" for key, value in result["phases"].items()),
            ]))
        print(
            f"summary\twall_p50={summary['wall_p50_ms']:.1f}ms\twall_p95={summary['wall_p95_ms']:.1f}ms\t"
            f"input_ready_p50={summary['input_ready_p50_ms']:.1f}ms\t"
            f"input_ready_p95={summary['input_ready_p95_ms']:.1f}ms\t"
            f"server_total_p50={summary['server_total_p50_ms']:.1f}ms\t"
            f"server_total_p95={summary['server_total_p95_ms']:.1f}ms"
        )


if __name__ == "__main__":
    main()
PY
