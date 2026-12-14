# Where We Left Off - 2026-12-13 14:00 EST

## Where We Left Off

**Revert is fully removed from the product** (UI Copy+Fork only, cards archived, all
plumbing deleted; `4eb4b43`, `0fe96c7`, `062f02a`) and all tests plus `ort-qa.sh all`
pass. **BUG-084 was refined** into a code-level vanilla parity evaluation with explicit
done criteria (`569b5da`): compare the pending question/permission suspend contract in
ORT against vanilla's source (not the binary), and move BUG-084 to `done` if checks #1-#2
pass and any remaining difference is vanilla-identical or separately tracked. Earlier:
H-030 closed (`8bfc44a`), H-028 QA'd + closed (`a29cee6`), INFRA-019 fixed (`580100f`).

`doing` is empty; the `qa` lane is still deep. The decision-layer program is owner-gated
(`SCOPE-020` -> `DECISION-019`).

## Needs Human Intervention

- **SCOPE-020** (todo): `attention: "Owner-only gate: live ScopeMux usage + explicit owner QA sign-off; also blocks all DECISION-* implementation until passed"` — paused.
- **DECISION-019** (todo): `attention: "Owner-only confirmation gate; blocked by SCOPE-020"` — paused.
- **FEAT-082** (hold): §2/§3 need a refinement pass. Do not start §2.
- **H-025** (handoff, `needs_human`): owner-only ScopeMux gate — blocked.

## BUG-084 — ready to evaluate (not implemented)

Refined card criteria (read `boards/todo/BUG-084-...`):
- **Reference is code-level only:** vanilla source in `$HOME/repos/opencode-modded` on
  `dev`, fetched fresh; record the commit. **That checkout does not exist on this
  machine today**, so step 1 of the evaluation is to provision it.
- **Do not run the vanilla binary.** Full OpenCode parity is deferred; only the
  pending question/permission suspend contract is in scope.
- **Done rule:** if checks #1 (main question) and #2 (main permission) pass and every
  other difference is vanilla-identical or tracked separately, move BUG-084 to `done`;
  otherwise keep only the concrete main-session gap.
- **Known candidate divergence:** a `task` subagent permission ask has no callback in
  the child runner, so it auto-approves (`routes.rs`); the evaluation must confirm
  vanilla's behavior and either match it or file the follow-up.

## Stale Handoffs

- **H-030**: archived; 7 cards `qa -> done` (`8bfc44a`).
- **H-028**: done + archived; QA re-verified (`a29cee6`).
- **H-029**: implementation-complete (PR #265/#266), QA pending; Linux/`mb1`-host specific.
- **H-023**: blocked (DECISION gate + FEAT-082 hold).

## Doing Review

- `doing` lane: empty.
- QA backlog: 100+ cards at `status: qa` — a program-level audit.

## Recommended Order

1. **Run the BUG-084 parity evaluation** — provision `$HOME/repos/opencode-modded` (`dev`),
   compare the six-item table against vanilla source, run the four `ort-qa` pause checks,
   then apply the done rule.
2. **QA-lane audit** — triage the `qa` cards for done-but-unmoved vs truly pending.
3. **Human gate** — SCOPE-020 -> DECISION-019 unblocks the DECISION-* program.

## Completed

- **H-030 closeout** (`8bfc44a`), **H-028 QA + closeout** (`a29cee6`), **INFRA-019 fix** (`580100f`).
- **Revert declined + fully removed**, all tests + `ort-qa.sh all` PASS (`4eb4b43`, `0fe96c7`, `062f02a`).
- **BUG-084 refined** into a code-level vanilla parity evaluation with done criteria (`569b5da`).

## Best Next Step

- **Execute the BUG-084 parity evaluation**: first clone/fetch the vanilla reference
  at `$HOME/repos/opencode-modded` (`dev`), then work the six-item table.

## Offer

- Start the BUG-084 evaluation next session, or take the QA-lane audit? [awaiting your pick]
