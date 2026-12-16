#!/usr/bin/env python3
"""Deterministic, model-agnostic OpenAI-compatible SSE mock provider for ORT QA.

This is the provider side of `scripts/qa/ort-qa-*.sh`. It speaks the OpenAI
chat-completions wire format that every custom / `@ai-sdk/openai-compatible`
provider in ORT shares (opencode-go, deepseek, openrouter, groq, ...), so a
check that uses it exercises a provider-agnostic path, not one vendor.

The key signal it produces is **connection close**: the harness aborts a turn
and then asserts this mock observed the client drop the HTTP stream. That is
what proves generation actually stopped, as opposed to the session merely
flipping to `idle` while the provider keeps producing tokens.

Scenarios (env `MOCK_SCENARIO`):
  reasoning_stream  emit reasoning deltas immediately, forever, no finish.
  text_stream       emit visible content deltas immediately, forever (load).
  reasoning_quiet   stay quiet (SSE comments only) for MOCK_QUIET_SECS, then
                    emit reasoning deltas forever. Models the "thinking with no
                    visible output" phase where interrupt historically hangs.
  text              emit a short text reply, then finish_reason stop + [DONE].
  question_call     first conversation step emits a `question` tool call, then
                    finishes; later steps emit a short text reply + stop. Used
                    to prove a pending question parks the run.
  permission_call   first conversation step emits a `read` tool call for an
                    out-of-workspace path (always asks permission), then
                    finishes; later steps finish with text. Used to prove a
                    pending permission parks the run.
  child_permission_call
                    first parent step calls the `task` tool; the child subagent's
                    first step emits a `read` tool call for an out-of-workspace
                    path (asks permission on the child session); after resolution
                    both child and parent finish with text. Used to prove child
                    permission asks park and surface on the parent session.

Env:
  MOCK_PORT       port to bind (default 0 = ephemeral; printed on stdout)
  MOCK_SCENARIO   scenario name (default reasoning_stream)
  MOCK_QUIET_SECS quiet-phase duration for reasoning_quiet (default 30)
  MOCK_DELTA_MS   delay between reasoning deltas (default 50)
  MOCK_LOG        JSONL event log path (default: stderr only)

The server prints the bound port as `MOCK_PORT=<port>` on the first stdout line
and flushes, so a shell harness can read it without polling.
"""

import json
import os
import sys
import threading
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

SCENARIO = os.environ.get("MOCK_SCENARIO", "reasoning_stream")
QUIET_SECS = float(os.environ.get("MOCK_QUIET_SECS", "30"))
DELTA_MS = int(os.environ.get("MOCK_DELTA_MS", "50"))
LOG_PATH = os.environ.get("MOCK_LOG", "")

_lock = threading.Lock()
_next_id = 0
_tool_call_emitted = False
_task_tool_emitted = False
_child_tool_emitted = False
_log_fh = None


def log(event, **fields):
    rec = {"event": event, "ts": time.time()}
    rec.update(fields)
    line = json.dumps(rec)
    with _lock:
        if _log_fh is not None:
            _log_fh.write(line + "\n")
            _log_fh.flush()
    sys.stderr.write(line + "\n")
    sys.stderr.flush()


def sse(obj):
    return ("data: " + json.dumps(obj) + "\n\n").encode()


class Handler(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, *_args):
        pass

    def _write(self, data):
        self.wfile.write(data)
        self.wfile.flush()

    def _send_headers(self):
        self.send_response(200)
        self.send_header("Content-Type", "text/event-stream")
        self.send_header("Cache-Control", "no-cache")
        self.send_header("Connection", "keep-alive")
        self.send_header("Transfer-Encoding", "chunked")
        self.end_headers()

    def _chunk(self, data):
        # HTTP/1.1 chunked framing so we can stream indefinitely without a
        # content-length, while still letting the peer close cleanly.
        self._write(("%x\r\n" % len(data)).encode() + data + b"\r\n")

    def do_GET(self):
        if self.path.rstrip("/").endswith("/models"):
            body = json.dumps(
                {"object": "list", "data": [{"id": "mock-model", "object": "model"}]}
            ).encode()
            self.send_response(200)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)
            return
        self.send_response(404)
        self.send_header("Content-Length", "0")
        self.end_headers()

    def do_POST(self):
        global _next_id, _tool_call_emitted, _task_tool_emitted, _child_tool_emitted
        length = int(self.headers.get("Content-Length", "0") or 0)
        body = {}
        try:
            raw = self.rfile.read(length)
            body = json.loads(raw or b"{}")
        except Exception:
            body = {}
        if "chat/completions" not in self.path:
            self.send_response(404)
            self.send_header("Content-Length", "0")
            self.end_headers()
            return

        tool_names = []
        for tool in body.get("tools") or []:
            if isinstance(tool, dict):
                fn = tool.get("function") or {}
                if isinstance(fn, dict) and fn.get("name"):
                    tool_names.append(fn["name"])
        roles = [
            m.get("role")
            for m in (body.get("messages") or [])
            if isinstance(m, dict)
        ]
        # A child subagent request carries the child prompt as a user message.
        # Only user content is checked, so the parent's assistant tool-call
        # arguments (which embed the same marker) do not misclassify the parent.
        is_child = False
        for m in body.get("messages") or []:
            if not isinstance(m, dict) or m.get("role") != "user":
                continue
            content = m.get("content")
            text = content if isinstance(content, str) else json.dumps(content)
            if "CHILD_PERMISSION_QA" in (text or ""):
                is_child = True
                break
        # A "conversation" step is one the agent runtime issues with the tool
        # catalogue, as opposed to the title/summary side requests. Only these
        # count toward a "second model step while a prompt is pending" signal.
        is_conversation = bool(tool_names) and "user" in roles

        with _lock:
            req_id = _next_id
            _next_id += 1
        log(
            "open",
            id=req_id,
            path=self.path,
            scenario=SCENARIO,
            conversation=is_conversation,
            tools=tool_names,
            roles=roles,
        )
        started = time.time()

        try:
            self._send_headers()

            # Title/summary side requests carry no tool catalogue. Streaming
            # scenarios must finish those quickly so the main conversation step
            # (the one these checks abort) is actually reached.
            if (
                not is_conversation
                and SCENARIO in ("reasoning_stream", "reasoning_quiet", "text_stream")
            ):
                self._chunk(
                    sse({"choices": [{"delta": {"content": "QA mock title."}}]})
                )
                self._chunk(sse({"choices": [{"delta": {}, "finish_reason": "stop"}]}))
                self._chunk(b"data: [DONE]\n\n")
                self._chunk(b"")
                log(
                    "closed",
                    id=req_id,
                    reason="finished",
                    secs=round(time.time() - started, 3),
                )
                return

            if SCENARIO == "child_permission_call":
                emit_tool = False
                with _lock:
                    if is_conversation and is_child and not _child_tool_emitted:
                        _child_tool_emitted = True
                        emit_tool = True
                    elif is_conversation and not is_child and not _task_tool_emitted:
                        _task_tool_emitted = True
                        emit_tool = True
                log(
                    "step",
                    id=req_id,
                    emit_tool=emit_tool,
                    conversation=is_conversation,
                    child=is_child,
                )
                if emit_tool:
                    if is_child:
                        name = "read"
                        args = {"file_path": "/etc/hostname"}
                    else:
                        name = "task"
                        args = {
                            "description": "QA child permission",
                            "prompt": "CHILD_PERMISSION_QA: read the hostname",
                            "subagent_type": "general",
                        }
                    self._chunk(
                        sse(
                            {
                                "choices": [
                                    {
                                        "delta": {
                                            "tool_calls": [
                                                {
                                                    "index": 0,
                                                    "id": "call_%d" % req_id,
                                                    "type": "function",
                                                    "function": {
                                                        "name": name,
                                                        "arguments": json.dumps(args),
                                                    },
                                                }
                                            ]
                                        }
                                    }
                                ]
                            }
                        )
                    )
                    time.sleep(DELTA_MS / 1000.0)
                    self._chunk(
                        sse({"choices": [{"delta": {}, "finish_reason": "tool_calls"}]})
                    )
                    self._chunk(b"data: [DONE]\n\n")
                    self._chunk(b"")  # terminal chunk
                    log(
                        "closed",
                        id=req_id,
                        reason="tool_call",
                        tool=name,
                        child=is_child,
                        secs=round(time.time() - started, 3),
                    )
                    return

                content = "QA mock child follow-up." if is_child else "QA mock follow-up."
                self._chunk(sse({"choices": [{"delta": {"content": content}}]}))
                time.sleep(DELTA_MS / 1000.0)
                self._chunk(sse({"choices": [{"delta": {}, "finish_reason": "stop"}]}))
                self._chunk(b"data: [DONE]\n\n")
                self._chunk(b"")  # terminal chunk
                log(
                    "closed",
                    id=req_id,
                    reason="finished",
                    child=is_child,
                    secs=round(time.time() - started, 3),
                )
                return

            if SCENARIO in ("question_call", "permission_call"):
                # Emit a single tool call on the first conversation step, then a
                # plain follow-up on any later step. A well-behaved runtime parks
                # on the tool (question / permission ask) and issues no later
                # step until the harness answers; a broken one continues here.
                emit_tool = False
                with _lock:
                    if is_conversation and not _tool_call_emitted:
                        _tool_call_emitted = True
                        emit_tool = True
                log("step", id=req_id, emit_tool=emit_tool, conversation=is_conversation)
                if emit_tool:
                    if SCENARIO == "question_call":
                        name = "question"
                        args = {
                            "questions": [
                                {
                                    "question": "Proceed with the QA question pause check?",
                                    "header": "QA confirm",
                                    "options": [
                                        {
                                            "label": "Proceed",
                                            "description": "Answer and resume the run",
                                        },
                                        {
                                            "label": "Stop",
                                            "description": "Reject and resume the run",
                                        },
                                    ],
                                }
                            ]
                        }
                    else:
                        name = "read"
                        args = {"file_path": "/etc/hostname"}
                    self._chunk(
                        sse(
                            {
                                "choices": [
                                    {
                                        "delta": {
                                            "tool_calls": [
                                                {
                                                    "index": 0,
                                                    "id": "call_%d" % req_id,
                                                    "type": "function",
                                                    "function": {
                                                        "name": name,
                                                        "arguments": json.dumps(args),
                                                    },
                                                }
                                            ]
                                        }
                                    }
                                ]
                            }
                        )
                    )
                    time.sleep(DELTA_MS / 1000.0)
                    self._chunk(
                        sse({"choices": [{"delta": {}, "finish_reason": "tool_calls"}]})
                    )
                    self._chunk(b"data: [DONE]\n\n")
                    self._chunk(b"")  # terminal chunk
                    log(
                        "closed",
                        id=req_id,
                        reason="tool_call",
                        tool=name,
                        secs=round(time.time() - started, 3),
                    )
                    return

                self._chunk(
                    sse({"choices": [{"delta": {"content": "QA mock follow-up."}}]})
                )
                time.sleep(DELTA_MS / 1000.0)
                self._chunk(
                    sse({"choices": [{"delta": {}, "finish_reason": "stop"}]})
                )
                self._chunk(b"data: [DONE]\n\n")
                self._chunk(b"")  # terminal chunk
                log(
                    "closed",
                    id=req_id,
                    reason="finished",
                    secs=round(time.time() - started, 3),
                )
                return

            if SCENARIO == "text":
                self._chunk(
                    sse({"choices": [{"delta": {"content": "QA mock reply."}}]})
                )
                time.sleep(DELTA_MS / 1000.0)
                self._chunk(
                    sse({"choices": [{"delta": {}, "finish_reason": "stop"}]})
                )
                self._chunk(b"data: [DONE]\n\n")
                self._chunk(b"")  # terminal chunk
                log("closed", id=req_id, reason="finished", secs=round(time.time() - started, 3))
                return

            if SCENARIO == "reasoning_quiet":
                # Keep the connection writable so a client drop is observable, but
                # emit no parseable events: the session sees a silent thinking gap.
                deadline = started + QUIET_SECS
                while time.time() < deadline:
                    self._chunk(b": ping\n\n")
                    time.sleep(0.25)

            # reasoning_stream / text_stream (or the tail of reasoning_quiet):
            # stream forever. text_stream drives the visible-content path so a
            # heavy-load check can exercise the TUI while updates are flowing.
            i = 0
            field = "content" if SCENARIO == "text_stream" else "reasoning_content"
            while True:
                self._chunk(
                    sse(
                        {
                            "choices": [
                                {
                                    "delta": {
                                        field: (
                                            ("streaming %d. " % i)
                                            if field == "content"
                                            else ("thinking %d... " % i)
                                        )
                                    }
                                }
                            ]
                        }
                    )
                )
                i += 1
                time.sleep(DELTA_MS / 1000.0)
        except (BrokenPipeError, ConnectionResetError, OSError) as exc:
            log(
                "closed",
                id=req_id,
                reason="client_disconnect",
                error=type(exc).__name__,
                secs=round(time.time() - started, 3),
            )
            return
        except Exception as exc:  # pragma: no cover - defensive
            log(
                "closed",
                id=req_id,
                reason="server_error",
                error=repr(exc),
                secs=round(time.time() - started, 3),
            )


def main():
    global _log_fh
    if LOG_PATH:
        _log_fh = open(LOG_PATH, "a", buffering=1)
    port = int(os.environ.get("MOCK_PORT", "0"))
    server = ThreadingHTTPServer(("127.0.0.1", port), Handler)
    server.daemon_threads = True
    bound = server.server_address[1]
    print("MOCK_PORT=%d" % bound, flush=True)
    log("listening", port=bound, scenario=SCENARIO)
    try:
        server.serve_forever()
    except KeyboardInterrupt:
        pass


if __name__ == "__main__":
    main()
