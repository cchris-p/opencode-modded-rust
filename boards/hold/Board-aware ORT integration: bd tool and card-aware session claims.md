---
id: "FEAT-082"
title: "Board-aware ORT integration: bd tool and card-aware session claims"
priority: "P2"
type: "feature"
area: "FEAT"
spec: "wiki/decision-layer.md"
status: "hold"
created: "2026-11-29"
---

# Board-aware ORT integration: bd tool and card-aware session claims

> **Parked 2026-12-10 (owner):** §1 (in-product `boards` tool) is delivered and was in
> QA. §2 (claim + card session-context banner) and §3 (lifecycle hook) are **on hold**:
> the card still needs a **refinement pass** that reviews OpenCode session data to decide
> where the boards workflow is most efficiently surfaced. Do not start §2 until refined.

## Summary

Give ORT a first-class, read-mostly **boards surface** and tie the agent work-claim
convention to the board card so there is **one** coordination record instead of two:

1. A native **`bd`/boards tool** that lists, reads, and (with explicit intent) creates or
   moves cards, so an agent does not shell out to `bd` and re-guess board state.
2. **Card-aware claims**: a session claim carries the card id(s) it owns, and the harness
   can show the active claim + card together.
3. A **session lifecycle hook** that claims on start and releases on exit/release, so the
   convention is no longer purely advisory (STD-047 weakness #2).

This card does **not** move the disposition or auto-mutate cards. Moving a card is an
explicit agent/human action; the tool just makes it precise and cheap.

## Why this exists

The boards workflow currently costs two kinds of overhead:

- **Context tax.** An agent re-reads `boards/` and `bd` output by hand. Jev-based board
  classification (`DECISION-018`) can propose the lane/type/duplicate, but there is no
  clean, structured way to *read* board state from inside the product.
- **Dual bookkeeping.** Work is tracked in the board card **and** in a separate
  `agent_roles.py` claim that does not know about the card (STD-047 weakness #8). Fleet
  practice is to reconcile the two by hand, and the claim's free-text scope can miss real
  overlaps.

Live evidence from this workspace (2026-11-29): `agent_roles.py list` reports `agent-1`
held by `session=matrillobase1:ses_dd7352…` while `whoami` in the same session resolves to
`matrillobase1:pid812110`, so `claim --force` was needed to take the slot the session
already effectively owned. Identity resolution is inconsistent (
`OPENCODE_RUN_ID` vs. PID fallback) — a claiming-friction defect, not a compute cost.

## Scope

### 1. `bd`/boards tool (in-product)

- **Read**: `list` (by lane/area/status), `show <id>`, `attention` (surface
  `attention:`/`needs_human` without clearing it), `duplicates` (via `bd -cd` or
  classification).
- **Write (explicit only)**: `new`, `move`/`promote`/`demote`, `notes` — each requires the
  card id or an explicit new-card payload; never implicit.
- **Constraints**: respect the active `board.toml` lanes (never invent lanes); keep
  `boards/<lane>/` flat; do not write to a repo that has no `board.toml`/`boards/`.
- **Implementation note**: prefer wrapping the existing `bd` CLI/contract rather than
  re-implementing board semantics, so the plugin remains the single source of truth.

### 2. Card-aware session claims

- A claim records `items` = the board card id(s) the session owns (the existing
  `agent_roles.py --items` field already supports this).
- The harness exposes current claim + owned card(s) in session context so a resumed
  session can see what it claimed without re-reading the registry.
- Optional: warn (never block) when an agent starts work on a card id whose area/prefix
  is claimed by another live session.

### 3. Session lifecycle hook

- Claim on session start using the **canonical cross-engine session identity** (the same
  process-tree walk used by `close-current-session.sh`), not an engine-specific variable.
- Release on normal exit and on `/release`; refresh a heartbeat while active.
- If claiming fails or the tool is absent, continue **without** a claim (advisory), and
  record that it was skipped.

## Constraints and boundaries

- **Read-mostly.** Do not auto-move, auto-close, auto-merge, or change a disposition from
  a decision or a claim. `DECISION-018` stays advisory.
- **Cross-engine.** Must not assume `OPENCODE_RUN_ID`; identity is the process-tree root
  PID with `OPENCODE_RUN_ID`/`OPENCODE_PID` as a fast-path hint (STD-047 "Cross-engine
  requirement").
- **Store ownership.** The claim store, atomicity, and cross-machine behavior are owned by
  the standards tool (`agent_roles.py`, STD-047/STD-048); this card consumes it and must
  not fork a second store.
- **Fleet safety.** Never kill, restart, or attach to another session's process; release
  only the current session's claim.
- **Human gates.** A card flagged `attention:`/`needs_human` is surfaced verbatim and
  never cleared by the tool.

## Dependencies

- `DECISION-003` (decision boundary) — for wiring `DECISION-018` proposals into the tool.
- `DECISION-018` (board-task classification gate) — the "propose" half of the loop.
- Standards `STD-047` (claim CLI, atomicity, cross-engine identity) and `STD-048`
  (cross-machine store). The identity-resolution defect above is a **standards-side fix**
  in `agent_roles.py`; this card depends on it for reliable lifecycle claims.

## Acceptance criteria

- An agent can list/read a card and see its lane, area, status, and attention flag from
  inside ORT without shelling out to `bd`.
- Creating or moving a card requires an explicit tool call with a card id/payload; no
  implicit writes occur from classification or claiming.
- A session's claim records the owned card id(s) and that binding is visible on resume.
- Session-start claim and exit/release work on both vanilla-identity and ORT-identity
  paths (no dependence on a single env var); a failed claim does not block the session.
- A card with `attention:`/`needs_human` is surfaced verbatim and is never cleared by the
  tool.
- A test asserts the tool does not write to `boards/` during read/classify operations and
  that unknown lanes are rejected.

## Non-goals

- A full GUI/board editor.
- Automatic card movement or disposition changes.
- Replacing `bd`/boards-plugin semantics with a divergent implementation.
- Cross-machine claim synchronization (that is `STD-048`).
- Fixing the standards `agent_roles.py` identity bug here (tracked there; this card links
  it).

## Verification

- Unit: tool schema + lane validation + read-only assertions on a temp `boards/` tree.
- Integration: run a real session, confirm claim is created on start, bound to a card id,
  visible via `whoami`/list, and released on exit.
- Cross-engine: repeat the claim/release path with the PID-identity path (ORT) and the
  Run-ID path (vanilla) to confirm both resolve the same session.
- Manual: `bd --check-attention` output matches what the tool surfaces for a flagged card.

## Related

- `DECISION-011` (model-tier routing), `DECISION-018` (board-task classification)
- `DECISION-002` (inventory, row 16), `docs/decision-inventory.md`
- Standards `STD-047`, `STD-048` (agent work-claiming convention)
- `wiki/decision-layer.md`, `wiki/workspace-intelligence.md`
- `invariants/decision-layer.md`, `board.toml`

## Dev Notes

### 2026-12-01 - first slice: in-product `boards` tool

Implemented section 1 (the read-mostly `bd`/boards tool) as a real built-in
tool, wrapping the `bd` CLI so the boards plugin stays the single source of
truth:

- New `crates/opencode-tool/src/boards.rs` (`BoardsTool`, tool id `boards`),
  registered in `create_default_registry`.
- Read actions: `list` (by lane or `all`, validated against `board.toml`),
  `show`, `status`, `attention`, `duplicates`, `claims`, `check_claims`.
  `attention`/`duplicates` are surfaced verbatim and never cleared; their
  non-zero `bd` exit (issues found) is treated as a successful read.
- Explicit write actions only: `new` (name + optional area), `promote`,
  `demote`, `remove`. Each requires a card id or a new-card payload and asks
  permission. `notes`/`--edit` is intentionally not exposed because it opens an
  interactive editor; use `bd --edit <id>` for that.
- Unknown lanes are rejected against the active `board.toml`; lane/board
  semantics are never re-implemented. Output is bounded to 50 KB.

### Deferred (not in this slice)

- **Section 2 lifecycle surfacing**: `claims`/`check_claims` now expose live
  claims and card ownership from inside ORT (`agent_roles.py --items` is the
  store); a richer "claim + card" session-context banner is not added yet.
- **Section 3 session lifecycle hook** (auto claim on start / release on exit):
  deferred behind the standards `agent_roles.py` identity fix (`STD-047`), which
  this card's Dependencies already name as a prerequisite.
- No decision-engine wiring yet (`DECISION-018` proposals are advisory and still
  gated on `DECISION-003`-`006`).

### Verification

- `cargo check -p opencode-tool` clean.
- `cargo test -p opencode-tool` clean (7 new `boards::tests` cover lane parsing,
  read-only read actions, all-lane default, unknown-lane rejection, explicit-id
  writes, write flagging, and unknown-action rejection).
- `cargo clippy -p opencode-tool` has no warnings for `boards.rs` (remaining
  warnings are pre-existing in other modules).
- Integration smoke: `bd --list-columns`, `bd --view`, `bd --check-attention`,
  `bd --claims`, and `bd --check-claims FEAT-082` all behave as the tool maps
  them.

### 2026-12-01 - merged (PR #213), remaining scope stays open

- **Merged** into `development` as PR #213 (`b3e4761`); remote and local
  `feature/FEAT-082-board-aware-bd-tool` branches deleted.
- This landed **section 1 only** (the read-mostly `boards` tool). Sections 2-3
  remain open on this card and are **not** delivered by the merge:
  - Section 2: richer "claim + card" session-context banner (read access via
    `claims`/`check_claims` is delivered).
  - Section 3: session lifecycle auto-claim/release on start/exit, blocked behind
    the standards `agent_roles.py` identity fix (`STD-047`).
- Card stays in `qa` (no QA report recorded; merge alone does not complete it).
  Remaining sections 2-3 need a follow-up pass before this card can go `done`.