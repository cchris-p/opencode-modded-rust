---
id: "BUG-123"
title: "Forked sessions reuse source message IDs and corrupt durable history"
priority: "P1"
type: "bug"
area: "BUG"
spec: "wiki/v1.md"
status: "done"
created: "2026-12-18"
updated: "2026-12-24"
---

# Forked sessions reuse source message IDs and corrupt durable history

## Intake

- Source: owner question/audit of the fork implementation after FEAT-095
- Severity: P1 — a live fork works until persistence/rehydration, then session
  history can be silently reassigned or lost
- Reported: 2026-12-18, by owner
- Product: `opencode-modded-rust` (session fork + SQLite persistence)

## Summary

Forking a session clones the source `SessionMessage` values into the new session
with their original message IDs and `session_id`. The durable `messages` table
uses `id` as a global primary key, so persisting both sessions collides on the
copied rows and moves them between the source and the fork. After a restart or
rehydration one session is missing its copied history (and a `before` fork can
split the source history). Session metadata such as `model_variant` is also not
carried into the fork.

## Reproduction

1. Start the server with persistent storage enabled.
2. Create a session with several user/assistant messages and sync it to storage.
3. Fork the session (`through` full session or `before` a user message).
4. Observe the live fork response (messages appear copied).
5. Sync to storage, restart/reload the server, and hydrate source and fork.

Expected: source retains its original history and the fork owns an independent
copy with distinct message IDs.

Actual: `messages` rows keyed by the copied message IDs end up owned by only one
session because `sync_for_session` upserts with
`ON CONFLICT(id) DO UPDATE SET session_id = excluded.session_id`.

## Evidence

- `crates/opencode-session/src/session.rs:1169` `fork` clones source messages
  directly (`msg.clone()` / `original.messages.clone()`), preserving original
  `id` and `session_id`.
- `crates/opencode-storage/src/schema.rs:49-50` declares `messages.id TEXT
  PRIMARY KEY` (not a composite key with `session_id`).
- `crates/opencode-storage/src/repository.rs:1279-1285`
  `sync_for_session` reassigns an existing message row's `session_id` on
  `ON CONFLICT(id)`.
- `crates/opencode-server/src/routes.rs:792-814` fork route persists both
  sessions via `persist_sessions_if_enabled`.
- `crates/opencode-server/src/server.rs:332-336` syncs message history for every
  hydrated session, so source and fork overwrite ownership of copied rows based
  on iteration order.
- Existing tests cover in-memory fork boundaries (`routes.rs:1710`) and the
  `tui-mouse` QA script runs against one live process without restart, so the
  durable failure is untested.

## Scope

- Give every copied message a fresh message ID and set its `session_id` to the
  new fork's session ID when forking (`through` and `before`).
- Re-id copied message parts and retarget `MessagePart.message_id` when it points
  at the source message ID; preserve tool-call IDs so tool calls/results stay
  linked.
- Copy safe source-session metadata (for example `model_variant`, model/agent
  fields) while excluding internal markers (`title_auto`, `deleted_message_ids`).
- Keep existing fork boundaries, title behavior, source session, and TUI flow
  unchanged.
- Add focused unit coverage for fork identity/independence and a persistence
  round-trip test that reloads both source and fork from SQLite.

## Non-goals

- Changing `messages` table schema to a composite primary key (fresh IDs are the
  smaller fix).
- Setting `parent_id` on forks (it would hide forks from the root session list).
- Compact-context fork modes (`FEAT-003`, `FEAT-004`).
- Reworking fork dialog UX or adding merge-back.

## Done when

- Forked messages have unique IDs, `session_id == fork.id`, and unique part IDs.
- Source messages keep their original IDs and `session_id`.
- Tool-call/result linkage, message order, content, timestamps, and usage survive
  the fork.
- Safe session metadata is carried into the fork; internal markers are not.
- After syncing to storage and reloading, both source and fork hydrate with their
  expected independent message histories.
- `cargo fmt --all`, workspace check/unit tests for session, storage, server, and
  TUI pass.

## Related items

- `FEAT-095` Message Actions menu parity and fork flow (source implementation)
- `FEAT-003` Add compact fork context for session branching
- `FEAT-004` Add in-session send-to-fork commands
## Work log (2026-12-18)

- Added `SessionMessage::fork_into` (`crates/opencode-session/src/message.rs`) to
  clone a message into another session with fresh `msg_` / `prt_` IDs and the
  fork's `session_id`; `MessagePart.message_id` is retargeted when it pointed at
  the source message. Tool-call IDs are preserved so tool calls/results stay
  paired.
- Updated `SessionManager::fork` (`crates/opencode-session/src/session.rs`) to
  use `fork_into` for both `through` and `before` boundaries, and to carry safe
  source session metadata (for example `model_variant`) while excluding
  `title_auto` and `deleted_message_ids`.
- Source sessions, boundaries, titles, and TUI flow are unchanged.
- Tests added/updated:
  - `opencode-session`: fork re-ids messages/parts, preserves tool links,
    metadata filtering, source session unchanged, `before` boundary.
  - `opencode-server`: updated fork boundary test for fresh IDs/session IDs and
    added `fork_persists_independent_histories_across_reload` (sync + reload from
    SQLite verifies source, through fork, and before fork each hydrate their own
    history).
- Verification run:
  - `cargo fmt --all --check` passed.
  - `cargo test -p opencode-session --lib fork` passed (2/2 targeted).
  - `cargo test -p opencode-server --lib` passed (109/109).
  - `cargo test -p opencode-tui --lib` passed (342/342).
  - `SCOPEMUX_SKIP_NATIVE_BUILD=1 cargo check --workspace --all-targets` passed.
  - `SCOPEMUX_SKIP_NATIVE_BUILD=1 cargo clippy --workspace --all-targets` completed
    with pre-existing warnings only.
  - Full `cargo test -p opencode-session --lib` had 2 pre-existing unrelated
    failures in `instruction::tests::test_find_up_*` (tempdir/symlink path
    assertions); all fork tests passed.
- Merged into `development` via PR #299 (merge commit `cbb8bda`); card remains
  in `qa` pending runtime QA on the merged development build (fork,
  restart/reload, verify both source and fork transcripts).

## Runtime QA pass (2026-12-24) — PASSED

Owner-directed QA pass for actual forking on the merged `development` build
(HEAD `1daa22d` + local QA/UI refinement, binary
`target/debug/opencode-modded-rust`).

- `scripts/qa/ort-qa.sh tui-mouse` PASSED end-to-end on a real tmux TUI:
  - clicked a visible earlier user prompt -> Message Actions -> Fork -> fork
    entry; a new `(fork #1)` session became active with the source retained and
    the selected prompt prefilled;
  - the fork boundary carried earlier source history (`SEED-0001` present) and
    excluded the selected message (`SEED-0023`);
  - after killing and restarting the server on the same isolated SQLite store,
    source (48 messages) and fork (44 messages) both hydrated with their
    expected histories;
  - source and fork message ID sets were disjoint and stable across reload
    (`independent_ids=ok`), confirming the BUG-123 fresh-ID persistence fix.
- Auxiliary QA harness fix: `scripts/qa/ort-qa-lib.sh` now provisions an empty
  canonical ORT DB inside the isolated QA `HOME` (`BUG-131` canonical-path rule)
  so the QA server can start without touching the operator store.
- Focused tests passed:
  - `cargo test -p opencode-session --lib fork` (2/2).
  - `cargo test -p opencode-server --lib fork` (2/2, including
    `fork_persists_independent_histories_across_reload`).
- Forking operation is accepted as passing with strong OpenCode vanilla parity.
