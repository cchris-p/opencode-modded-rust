# Where We Left Off - 2026-12-13 14:00 EST

## Where We Left Off

**Revert is fully removed from the product.** The UI now offers **Copy** and **Fork** only
("Rewind prompt" dropped; `4eb4b43`), the cards are archived (`0fe96c7`), and the dead
plumbing is gone (`062f02a`): `POST /session/{id}/revert`, `DELETE .../revert`,
`POST .../unrevert`, `RevertManager` (`revert.rs`), the worktree `Snapshot`
(`snapshot.rs`), `revert_card.rs`, `SessionRevert`/`Session.revert`, the SQLite `revert`
column read/write, the `/undo` + `/redo` commands/handlers/keybindings, the CLI
`debug snapshot` subcommands, and the now-unused summary snapshot diff.

Verification: `cargo check --workspace` clean; `cargo test` — session 193 (only the two
pre-existing macOS `instruction::test_find_up_*` failures), TUI 325, storage 8, server 96;
rebuilt binary; `scripts/qa/ort-qa.sh all` → **ALL CHECKS PASSED** (incl. `tui-mouse`:
Message Actions → Fork). Earlier this session: H-030 closed (`8bfc44a`), H-028 QA'd +
closed (`a29cee6`), INFRA-019 fixed (`580100f`, in `qa`).

`doing` is empty; the `qa` lane is still deep. The decision-layer program is owner-gated
(`SCOPE-020` -> `DECISION-019`).

## Needs Human Intervention

- **SCOPE-020** (todo): `attention: "Owner-only gate: live ScopeMux usage + explicit owner QA sign-off; also blocks all DECISION-* implementation until passed"` — paused.
- **DECISION-019** (todo): `attention: "Owner-only confirmation gate; blocked by SCOPE-020"` — paused.
- **FEAT-082** (hold): §2/§3 need a refinement pass. Do not start §2.
- **H-025** (handoff, `needs_human`): owner-only ScopeMux gate — blocked.

## Notes

- DB: the `sessions.revert` column was dropped from the schema for new databases. Existing
  databases keep the now-unused nullable column; no query reads or writes it, so no
  migration is required.
- `PartType::Snapshot` (message part) and `SessionUpdate::Snapshot` (session state) are
  unrelated and retained.

## Stale Handoffs

- **H-030**: archived; 7 cards `qa -> done` (`8bfc44a`).
- **H-028**: done + archived; QA re-verified (`a29cee6`).
- **H-029**: implementation-complete (PR #265/#266), QA pending; Linux/`mb1`-host specific.
- **H-023**: blocked (DECISION gate + FEAT-082 hold).

## Doing Review

- `doing` lane: empty.
- QA backlog: 100+ cards at `status: qa` — a program-level audit.

## Recommended Order

1. **QA-lane audit** — triage the `qa` cards for done-but-unmoved vs truly pending.
2. **BUG-084** — P1 display/state honesty recurrence; deep (live repro, descendant permission aggregation, subagent permission callback, pending-sync-while-running).
3. **Human gate** — SCOPE-020 -> DECISION-019 unblocks the DECISION-* program.

## Completed

- **H-030 closeout** (`8bfc44a`), **H-028 QA + closeout** (`a29cee6`), **INFRA-019 fix** (`580100f`).
- **Revert declined** — cards archived, menu Copy+Fork, `4eb4b43` + `0fe96c7`.
- **Revert plumbing removed** — routes, RevertManager, snapshots, card, session field, DB column, undo/redo, CLI debug (`062f02a`); all tests + `ort-qa.sh all` PASS.

## Best Next Step

- **Triage the QA lane**, then BUG-084. The revert decision and cleanup are fully closed.

## Offer

- Start the QA-lane audit, or take BUG-084 next? [awaiting your pick]
