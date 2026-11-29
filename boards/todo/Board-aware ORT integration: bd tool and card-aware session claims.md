---
id: "FEAT-082"
title: "Board-aware ORT integration: bd tool and card-aware session claims"
priority: "P2"
type: "feature"
area: "FEAT"
spec: "wiki/decision-layer.md"
status: "todo"
created: "2026-11-29"
---

# Board-aware ORT integration: bd tool and card-aware session claims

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
