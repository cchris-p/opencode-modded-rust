---
id: "BUG-088"
title: "Manual /compact does not compact: route and response mismatch, and auto-compaction is invisible"
priority: "P2"
type: "bug"
area: "BUG"
spec: "invariants/coding-session-behavior.md"
status: "qa"
created: "2026-12-06"
updated: "2026-12-06"
---

# Manual `/compact` does not compact; auto-compaction is invisible

## Intake

- Source: owner report (session on `ollama/inkling-2-mini:latest`, ms1)
- Severity: P2 — the compaction command never compacts, but auto-compaction still
  keeps long sessions alive, so there is a workaround (start fresh / wait for auto).
- Product: `opencode-modded-rust` (ORT)

## Summary

The `/compact` command path is broken at three layers:

1. **Route mismatch.** The TUI posts to `POST /session/{id}/compact`
   (`crates/opencode-tui/src/api.rs`), but the server registers
   `POST /session/{id}/compaction` (`crates/opencode-server/src/routes.rs`). The TUI
   call returns `404 Not Found`, so the command never reaches the server.
2. **Wrong response shape.** Even on the registered route, `start_compaction` returned
   `SessionInfo` (no `success`), so the TUI's `CompactResponse { success }`
   deserialization would have failed.
3. **No compaction at all.** `start_compaction` only called `session.start_compacting()`
   (flipped status to `compacting`) and never ran any compaction. Auto-compaction, by
   contrast, runs `compact_history` in the prompt loop.

Auto-compaction itself was also not visible: the `Compaction` part that
`compact_history` inserts was dropped twice — the server's `part_to_info` returned
`text: null` for it (so the TUI discarded it), and `parts_to_content` dropped it when
building the model request (so the summary never reached the model either).

## Reproduction (live, pre-fix)

Started `target/debug/opencode-modded-rust serve --port 18999 --cwd /tmp/opencode`
(stale binary, before this fix), created a session, then:

```
POST /session/<id>/compact      -> HTTP 404      (TUI path; route not registered)
POST /session/<id>/compaction   -> HTTP 200      (only flips status; JSON has no "success",
                                                  no compaction part inserted)
```

Code evidence: `crates/opencode-tui/src/api.rs` used `/session/{id}/compact`; the route
table in `crates/opencode-server/src/routes.rs` registers `/{id}/compaction`.

## Root cause

The manual and automatic compaction paths were never unified. The command had a
different endpoint, a different response contract, and no implementation; auto
compaction and the TUI/server part converters each dropped the compaction marker.

## Fix

- `crates/opencode-session/src/prompt.rs`
  - Add `pub fn compact_session_history(session: &mut Session)` wrapping the same
    `compact_history` used by proactive/reactive auto-compaction, so manual and
    automatic compaction run identical logic.
  - Include the `Compaction` summary in `parts_to_content` so the summary reaches the
    model as assistant context (previously dropped, losing the only trace of the
    compacted history).
- `crates/opencode-server/src/routes.rs`
  - `start_compaction` now runs `compact_session_history`, broadcasts
    `session.updated`, persists, and returns `{ success, compacted, summary }`.
  - `part_to_info` returns the compaction summary as `text` so the TUI can render it.
  - `session_parts_to_provider_content` forwards the compaction summary as text.
- `crates/opencode-tui/src/api.rs`
  - Call `POST /session/{id}/compaction`.
  - Extend `CompactResponse` with `compacted`/`summary`.
- `crates/opencode-tui/src/app/app.rs`
  - Report "nothing to compact" vs success; map `compaction` parts to a new
    `ContextMessagePart::Compaction`.
  - Render a distinct "Session compacted" block (manual and automatic look the same).
- `crates/opencode-tui/src/context/session_context.rs`, `components/session.rs`
  - Add the `Compaction { summary }` message part and its render/hash arms.

## Verification

- New test `compact_session_history_matches_auto_compaction` proves the manual entry
  point inserts a `Compaction` part and preserves the latest prompt; passes.
- `cargo test -p opencode-session -p opencode-tui -p opencode-server` all pass;
  `cargo fmt --all` clean.
- Live reproduction above confirms the pre-fix 404 / status-only behavior. Re-running
  the same calls against a rebuilt binary (requires the native scopemux artifacts,
  which are not present on this host) is the remaining end-to-end check.

## Delivery

- Landed via PR #230 into `development` (rebased cleanly on merged BUG-087).
- Internal suite green on the PR tree; the end-to-end `/compaction` + rendered
  block check on a rebuilt native binary remains the QA confirmation.

## Remaining / follow-ups

- Rebuild with native artifacts (`ort-build`) and confirm `POST /session/{id}/compaction`
  returns `{success:true}` and the TUI shows the "Session compacted" block.
- A future improvement could wire the fuller LLM-based `CompactionEngine::process`
  (`crates/opencode-session/src/compaction.rs`) in place of the heuristic summary; this
  card only aligns manual to the existing (working) auto path.

## Release (2026-12-06)

- Shipped in **v0.1.9** (release PR #231, merge `aa30164`).
- Fleet deploy verified at `aa30164` on all active machines (incl. xp-farmer
  after a transient SSH-unreachable retry).
- Remaining gate: live QA on the released build — `/compact` must compact and
  render the "Session compacted" block (native artifacts now present on the
  fleet, so `POST /session/{id}/compaction` returning `{success:true}` can be
  confirmed end-to-end).
- Policy (2026-12-06): live gate on shipped v0.1.9. Per
  `invariants/qa/README.md` (90-day shipped-unverified auto-close), if no defect
  is reported by **2027-03-06**, move to `done` (Fixed) with the ship/deploy
  evidence unless a harness check closes it sooner.
