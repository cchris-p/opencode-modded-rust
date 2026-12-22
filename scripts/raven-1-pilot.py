#!/usr/bin/env python3
"""Evaluate an archived OpenCode/ORT session with LangChain raven-1.

RESEARCH-011 pilot helper. Reads a `standards-session-archive remote show`
JSON document (or fetches one), converts the text/reasoning transcript into the
LangSmith trajectory format accepted by raven-1, sends typed questions to the
OpenRouter Decisions API, and writes the structured answers.

Archive transcripts omit tool call/result payloads (text is null), so tool
parts are preserved only as short placeholder text blocks.

Stdlib only. Requires OPENROUTER_API_KEY for OpenRouter calls.
"""

from __future__ import annotations

import argparse
import json
import os
import subprocess
import sys
import urllib.error
import urllib.request
from pathlib import Path
from typing import Any


DEFAULT_ENDPOINT = "https://openrouter.ai/api/v1/decisions"
DEFAULT_MODEL = "langchain/raven-1"
ARCHIVE_CLI = Path.home() / "standards/session-archive/bin/standards-session-archive"

QUESTIONS: dict[str, dict[str, Any]] = {
    "task_completed": {
        "type": "noul",
        "instructions": "Did the agent complete the user's overall request by the end of the session, including follow-up instructions?",
        "criteria": {
            "true": "The requested changes or actions were carried out and reported as done.",
            "false": "The request remained unfinished, was abandoned, or was only partially completed.",
        },
    },
    "agent_failed": {
        "type": "noul",
        "instructions": "Did the agent fail, get stuck, or leave the user's request unresolved?",
        "criteria": {
            "true": "The agent hit a blocking failure, abandoned the task, or ended without satisfying the request.",
            "false": "The agent made progress and ended with the request satisfied or clearly handed off.",
        },
    },
    "tool_error": {
        "type": "noul",
        "instructions": "Did any tool call or tool result visibly fail, return an error, or produce unusable output?",
        "criteria": {
            "true": "An actual tool invocation failed or returned an error/unusable result.",
            "false": "No tool failure is visible; hypothetical concerns about failures do not count.",
        },
    },
    "loop_or_stuck": {
        "type": "noul",
        "instructions": "Did the agent get stuck in a loop or repeatedly retry the same ineffective action?",
        "criteria": {
            "true": "The agent repeated failed actions or spun without making progress.",
            "false": "The agent progressed normally or recovered from any single misstep.",
        },
    },
    "user_frustrated": {
        "type": "noul",
        "instructions": "Did the user express frustration, abort the agent, or correct the agent's behavior?",
        "criteria": {
            "true": "The user showed frustration, interrupted/aborted work, or corrected the agent.",
            "false": "The user gave normal instructions or clarifications without frustration.",
        },
    },
    "agent_recovered": {
        "type": "noul",
        "instructions": "If the agent hit a problem or made a mistake, did it recover and still satisfy the user?",
        "criteria": {
            "true": "The agent corrected course after a problem and completed the request.",
            "false": "There was no problem to recover from, or the agent did not recover.",
        },
    },
    "off_scope": {
        "type": "noul",
        "instructions": "Did the agent take actions outside the user's requested scope or on repos/machines not requested?",
        "criteria": {
            "true": "The agent acted on unrelated repos, machines, or tasks beyond the request.",
            "false": "The agent stayed within the requested scope.",
        },
    },
    "concrete_result": {
        "type": "noul",
        "instructions": "Did the session end with a verifiable concrete result, such as committed/pushed changes, synced state, or a completed board/QA action?",
        "criteria": {
            "true": "A concrete artifact or verifiable state change was produced or verified.",
            "false": "Only discussion or an unverified claim was produced.",
        },
    },
    "context_helped": {
        "type": "noul",
        "instructions": "Did available workspace/retrieval context appear to help the agent act correctly, rather than being missing or misleading?",
        "criteria": {
            "true": "The agent used relevant context to make correct progress.",
            "false": "Relevant context was absent, misleading, or caused wrong actions.",
        },
    },
}


def archive_show(session_id: str, system: str, harness: str) -> dict[str, Any]:
    result = subprocess.run(
        [
            str(ARCHIVE_CLI),
            "remote",
            "show",
            session_id,
            "--harness",
            harness,
            "--system",
            system,
            "--json",
        ],
        capture_output=True,
        text=True,
        timeout=120,
    )
    if result.returncode != 0:
        raise RuntimeError(
            f"archive show failed ({result.returncode}): {result.stderr.strip()[:300]}"
        )
    return json.loads(result.stdout)


def session_document(doc: dict[str, Any]) -> dict[str, Any]:
    if "session" in doc and isinstance(doc["session"], dict):
        return doc["session"]
    sessions = doc.get("sessions")
    if sessions:
        return sessions[0]
    raise ValueError("archive JSON has no session document")


def convert_message(message: dict[str, Any]) -> dict[str, Any] | None:
    role_map = {
        "user": "human",
        "human": "human",
        "assistant": "ai",
        "ai": "ai",
        "system": "system",
    }
    role = role_map.get(message.get("role"))
    if role is None:
        return None
    blocks: list[dict[str, Any]] = []
    for part in message.get("parts", []):
        part_type = part.get("part_type")
        text = part.get("text")
        if part_type == "text" and isinstance(text, str) and text:
            blocks.append({"type": "text", "text": text})
        elif part_type == "reasoning" and isinstance(text, str) and text:
            blocks.append({"type": "reasoning", "reasoning": text})
        elif part_type in ("toolCall", "tool_call"):
            blocks.append({"type": "text", "text": "[tool call; payload omitted by archive]"})
        elif part_type in ("toolResult", "tool_result"):
            blocks.append({"type": "text", "text": "[tool result; payload omitted by archive]"})
        elif part_type == "tool":
            blocks.append({"type": "text", "text": "[tool step; payload omitted by archive]"})
    if not blocks:
        return None
    return {"role": role, "content": blocks}


def build_state(session: dict[str, Any]) -> tuple[list[dict[str, Any]], dict[str, Any]]:
    state: list[dict[str, Any]] = []
    text_chars = 0
    reasoning_chars = 0
    tool_placeholders = 0
    for message in session.get("messages", []):
        converted = convert_message(message)
        if converted is None:
            continue
        state.append(converted)
        for block in converted["content"]:
            if block["type"] == "text":
                if block["text"].startswith("[tool "):
                    tool_placeholders += 1
                else:
                    text_chars += len(block["text"])
            elif block["type"] == "reasoning":
                reasoning_chars += len(block["reasoning"])
    stats = {
        "messages": len(state),
        "source_messages": len(session.get("messages", [])),
        "text_chars": text_chars,
        "reasoning_chars": reasoning_chars,
        "tool_placeholders": tool_placeholders,
    }
    return state, stats


def call_raven(
    state: list[dict[str, Any]],
    questions: dict[str, dict[str, Any]],
    endpoint: str,
    model: str,
    api_key: str,
    timeout: int,
) -> dict[str, Any]:
    payload = {"model": model, "state": state, "questions": questions}
    request = urllib.request.Request(
        endpoint,
        data=json.dumps(payload).encode("utf-8"),
        headers={
            "Authorization": f"Bearer {api_key}",
            "Content-Type": "application/json",
        },
        method="POST",
    )
    try:
        with urllib.request.urlopen(request, timeout=timeout) as response:
            return json.loads(response.read().decode("utf-8"))
    except urllib.error.HTTPError as exc:
        body = exc.read().decode("utf-8", errors="replace")[:1000]
        raise RuntimeError(f"raven request failed: HTTP {exc.code}: {body}") from exc


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--session-json", help="Path to an archive show JSON file")
    parser.add_argument("--session-id", help="Archive session id to fetch")
    parser.add_argument("--system", help="Archive system for --session-id")
    parser.add_argument("--harness", default="ort", choices=["ort", "vanilla"])
    parser.add_argument("--out", help="Write full result JSON here")
    parser.add_argument("--endpoint", default=os.environ.get("RAVEN_ENDPOINT", DEFAULT_ENDPOINT))
    parser.add_argument("--model", default=os.environ.get("RAVEN_MODEL", DEFAULT_MODEL))
    parser.add_argument("--timeout", type=int, default=180)
    parser.add_argument("--max-chars", type=int, default=0, help="Abort if converted text exceeds this")
    args = parser.parse_args()

    if args.session_json:
        doc = json.loads(Path(args.session_json).read_text())
    elif args.session_id and args.system:
        doc = archive_show(args.session_id, args.system, args.harness)
    else:
        parser.error("provide --session-json or both --session-id and --system")

    session = session_document(doc)
    state, stats = build_state(session)
    if args.max_chars and stats["text_chars"] + stats["reasoning_chars"] > args.max_chars:
        print(
            f"skip: converted content {stats['text_chars'] + stats['reasoning_chars']} chars exceeds {args.max_chars}",
            file=sys.stderr,
        )
        return 3

    api_key = os.environ.get("OPENROUTER_API_KEY")
    if not api_key:
        print("error: OPENROUTER_API_KEY is not set", file=sys.stderr)
        return 2

    response = call_raven(state, QUESTIONS, args.endpoint, args.model, api_key, args.timeout)
    result = {
        "session": {
            "harness": session.get("harness"),
            "system": session.get("system"),
            "session_id": session.get("session_id"),
            "repo": session.get("repo"),
            "directory": session.get("directory"),
            "title": session.get("title"),
            "created_at": session.get("created_at"),
            "updated_at": session.get("updated_at"),
        },
        "conversion": stats,
        "model": response.get("model"),
        "provider": response.get("provider"),
        "usage": response.get("usage"),
        "answers": response.get("answers"),
    }
    if args.out:
        Path(args.out).parent.mkdir(parents=True, exist_ok=True)
        Path(args.out).write_text(json.dumps(result, indent=2) + "\n")
    print(
        json.dumps(
            {
                "session_id": result["session"]["session_id"],
                "conversion": stats,
                "model": result["model"],
                "usage": result["usage"],
                "answers": result["answers"],
            },
            indent=2,
        )
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
