---
id: "H-023"
title: "Boards-workflow streamlining (Jev classification + ORT board surface + card-aware claims) - Handoff"
status: "ready"
created: "2026-11-29"
updated: "2026-11-29"
owner: ""
target: "development"
blocked_reason: ""
needs_human: ""
items: ["DECISION-011", "DECISION-018", "FEAT-082"]
---

# Boards-workflow streamlining - Handoff

## Objective

Streamline the boards workflow (`bd` / `board.toml` / `boards/`) with the three product
levers identified this session, without letting any classifier mutate board state:

- **Jev** for typed board/task classification (lane/type/area/next-action/duplicate).
- **ScopeMux** as a cheap context input (locate/slice existing cards), not a decision maker.
- **ORT** as the host surface that reads board state and binds agent claims to cards.

The agent work-claiming convention is **not** removed; it is collapsed into the board card
so there is one coordination record instead of two.

## Covered items

- `DECISION-011` — Wave 2 gate: model-tier routing (narrowed; board half split out).
- `DECISION-018` — Board-task classification gate (Jev), advisory only.
- `FEAT-082` — Board-aware ORT integration: in-product `bd` tool + card-aware session
  claims + session lifecycle hook.

## Dependencies and order

The Jev classification depends on the decision-layer substrate, which is **not built yet**.
All three cards are `todo` and refined; none is implemented.

Order:

1. **Decision-layer substrate** (blocking for `DECISION-018`, not for `FEAT-082`):
   `DECISION-003` boundary/registry → `DECISION-004` engine client → `DECISION-005`
   shadow/log/replay → `DECISION-006` evaluation harness.
2. **`FEAT-082`** can start in parallel (read-only `bd` surface + claim binding do not need
   the decision engine); wire `DECISION-018` proposals in once the substrate exists.
3. **`DECISION-018`** after the substrate; shadow-mode on the ~200-card holdout before any
   promotion past `advisory`.
4. **Standards fix** (external): `agent_roles.py` identity-resolution bug (see below) is a
   `STD-047` prerequisite for reliable lifecycle claims.

## Locked decisions (do not re-open)

- Classifiers **propose**; runtime/human **disposes** (`invariants/decision-layer.md`).
  No auto-move, auto-close, auto-merge, or disposition change.
- `DECISION-011` is now **model-tier routing only**; board/task classification is
  `DECISION-018` (split 2026-11-29).
- Board suggestions must use real lanes from the active `board.toml`; never invent a lane
  (no `completed` lane).
- The standards tool (`agent_roles.py`) remains the single claim store; `FEAT-082` consumes
  it and must not fork a second store. Cross-machine claims stay `STD-048`.
- Never change the global/default model (`AGENTS.md` "Default Model And Per-Launch
  Overrides").

## Observed claiming friction (evidence)

Live in this workspace (2026-11-29):

- `agent_roles.py list` reported `agent-1` held by
  `session=matrillobase1:ses_dd7352935…` while `whoami` in the same session resolved to
  `matrillobase1:pid812110`; `claim --force` was needed to take the slot the session
  effectively already owned.
- Root cause: identity resolution uses `OPENCODE_RUN_ID` when present but falls back to
  `OPENCODE_PID`; the two paths do not agree. This is a **standards** defect
  (`~/standards/opencode/scripts/agent_roles.py`), tracked by `STD-047`.
- Secondary: free-text scope weakens overlap detection, and machine-local storage gives
  no cross-host safety (`STD-048` pending).

## Cross-repo coordination

- **This repo** (`opencode-modded-rust`): board cards + wiki (done this session),
  `FEAT-082` implementation.
- **Standards** (`~/standards`): `agent_roles.py` identity fix and optional claim↔card
  binding enforcement; owned by `STD-047`/`STD-048`.

## Verification

- Board: `bd --check-duplicates` (clean; the pre-existing `BUG-042` duplicate is
  unrelated) and `bd --list-columns todo` shows all three cards.
- Cards: `grep -n '^id:'` confirms unique ids; `status` matches lane.
- For `DECISION-018`/`FEAT-082` implementation, see their per-card "Verification" sections
  (offline ~200-card eval, read-only assertion against a temp `boards/` tree, cross-engine
  claim/release).

## Next Agent Instructions

**Current state:** `FEAT-082` section 1 (read-mostly `boards` tool) is merged on
`development` (PR #213 / `b3e4761`) and its card sits in `qa`. `FEAT-082` sections
2-3 (claim banner; lifecycle hook) and `DECISION-018` remain unimplemented.
`DECISION-011` is narrowed to model-tier routing. Decision-layer substrate
(`DECISION-003`-`006`) is still `todo`.

**Start here:** read `boards/qa/Board-aware ORT integration: bd tool and card-aware session claims.md`
("Dev Notes" -> deferred) and `boards/todo/Board-task classification gate (Jev).md`;
confirm the substrate status of `DECISION-003`-`DECISION-006`.

**Verify (current state):**
- `bd --status FEAT-082` -> `qa`; `bd --list-columns todo | grep -E 'DECISION-018'`
  still lists it.
- `git log --oneline -3` shows the PR #213 merge on `development`.
- `cargo test -p opencode-tool boards` -> 7 boards tests pass.

**Known issues:** decision-layer substrate (`DECISION-003`-`006`) is still `todo`;
`agent_roles.py` identity mismatch needs a standards fix (`STD-047`) before lifecycle
claims (FEAT-082 section 3) are reliable.

**Gates:** `DECISION-018` cannot pass `advisory` without the `DECISION-006` eval pack and an
owner sign-off. No card goes to `done` without recorded QA.

**Do not:** auto-move cards, change dispositions, merge into `main`, or promote without QA.

**References:** `DECISION-011`, `DECISION-018`, `FEAT-082`,
`wiki/decision-layer.md`, `invariants/decision-layer.md`, `docs/decision-inventory.md`
(row 16), `STD-047`, `STD-048`.

## Completion

- Created/refined: `DECISION-011`, `DECISION-018`, `FEAT-082` (all `todo`).
- Cross-refs: `wiki/decision-layer.md`, `boards/refinement/System-1 decision layer (Jev-Laya) epic.md`.
- Remaining gate: implement `FEAT-082` (parallel-safe) and, after the decision substrate,
  `DECISION-018` in shadow mode.

## Completed with

- 2026-12-01: `FEAT-082` **section 1** (read-mostly `boards` tool wrapping `bd`)
  merged into `development` via PR #213 (`b3e4761`). Card left in `qa`.
  Sections 2-3 (claim banner; lifecycle hook behind `STD-047`) remain open on the
  card, so this handoff is still **partial**, not archive-ready.
- Still pending in this handoff: `DECISION-018` (after the `DECISION-003`-`006`
  substrate) and `FEAT-082` sections 2-3.
