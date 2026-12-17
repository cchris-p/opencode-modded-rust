# Where We Left Off - 2026-12-17 01:25 UTC

## Where We Left Off

Newest merged work is on `development`, and `doing` is empty. Since the
2026-12-15 QA-lane audit (which classified 106 `qa` cards and promoted 18 to
`done`), these items landed or moved into QA:

- **`FEAT-099` / `H-031` completed and archived** (`ca8a0ba`): ORT fleet-default
  and per-session model selection aligned with the centralized config
  convention; `BUG-077` closed; standards cleanup tracked in `STD-235`.
- **Launcher alias standard `STD-234`** (standards): only `ort`, `orti`, `ortii`
  exist; local models are hardcoded once in `opencode-config` (`_ORTI_MODEL`,
  `_ORTII_MODEL`); docs renamed to `docs/orti-profile.md` /
  `docs/ortii-profile.md`; `STD-235` duplicate resolved as **`STD-237`**
  (shared `local-models-workspace` scratch).
- **ScopeMux H-032 completed** (`BUG-116` map-build timeout/fallback, `BUG-112`
  native log flood); both cards are in `qa`. The map-build card was originally
  filed as duplicate `BUG-111` and renumbered **`BUG-116`**.
- **`FEAT-101` paged transcript loading** merged (`61f8e7a`), in `qa`.
- **`FEAT-102` long-session performance telemetry** merged (`c79d37b`), in `qa`;
  standards ingest is `STD-238` (standards commits `4088e89`, `18b7141`) with
  the CaveHouse/OPS-007 deploy and fleet read check still to verify.
- **`BUG-103` unbounded session memory** in `qa` for its interactive TUI
  bound-breach/resume-hint gate on mb1.
- **Duplicate-ID audit cleanup**: active IDs fixed to `BUG-116`, `BUG-117`
  (show-running-version), `BUG-118` (held Anthropic empty-turn); archived
  historical duplicates `BUG-042` and `FEAT-099` annotated and marked archived;
  standards has zero duplicate IDs. ORT active/done lanes have zero duplicate
  IDs.

Current lane counts: `todo=59`, `refinement=7`, `doing=0`, `qa=94`, `hold=13`.
QA backlog remains the main agent-facing surface; full 2026-12-15 triage is in
`work-logs/2026-12-15-qa-lane-audit.md`.

## Needs Human Intervention

- **SCOPE-020** (todo): `attention: "Owner-only gate: live ScopeMux usage + explicit owner QA sign-off; also blocks all DECISION-* implementation until passed"` — paused.
- **DECISION-019** (todo): `attention: "Owner-only confirmation gate; blocked by SCOPE-020; blocks all DECISION-* implementation"` — paused.
- **FEAT-082** (hold): §2/§3 need a refinement pass. Do not start §2.
- **H-025** (handoff, `needs_human`): owner-only ScopeMux gate — blocked.
- **H-023** (handoff): partial — `DECISION-018` blocked on decision-layer substrate; `FEAT-082` §2-3 blocked on `STD-047`.
- **STD-178** (standards hold): root-cause duplicate IDs when a checkout is
  behind remote; accepted owner disposition is **do not implement unless
  reversed**. Practical guard: pull before `bd -n`, run `bd --check-duplicates`
  before push.

## Stale Handoffs

- **H-029** (session resource containment): `partial` — `BUG-102` is `done`;
  `BUG-103` remains in `qa` for its interactive TUI bound-breach/resume-hint
  gate on mb1 (90-day backstop 2027-03-12). Not archive-ready until `BUG-103`
  leaves `qa`.
- **H-023** (boards-workflow streamlining): `partial`.
- **H-025** (decision-layer readiness): `not-started`, `needs_human`.
- **H-031** (FEAT-099): complete and archived (`status: done`).
- **H-032** (ScopeMux map-build/log-flood): `complete`; follow-up QA lives on
  `BUG-116`/`BUG-112` in `qa`.
- No archive-ready handoffs are waiting.

## Doing Review

- `doing` lane: empty.
- `qa`: **94** cards. Newest merged cards needing merged-`development` QA:
  - `FEAT-101` — paged transcript loading; unit/storage evidence is recorded,
    live TUI acceptance and merged-build verification remain.
  - `FEAT-102` — long-session telemetry; completed-turn TUI sample is recorded;
    `STD-238` CaveHouse collector deploy/read check remains.
  - `BUG-103` — session-memory bound; interactive TUI bound-breach/resume-hint
    QA remains.
  - `BUG-116` / `BUG-112` — ScopeMux map-build fallback and native log flood;
    merged-development/build verification remains.
  - `BUG-117` — running version display; live merged-build check remains.
- Agent-QA quick wins from the prior audit remain: `INFRA-013`, `INFRA-014`,
  `BUG-110`, `DECISION-002`.

## Recommended Order

1. **Owner human gate** — SCOPE-020 -> DECISION-019 unblocks the DECISION-*
   program.
2. **Merged-development QA for the newest cards** — `FEAT-101`, `FEAT-102`
   (with `STD-238` CaveHouse gate), `BUG-103`, `BUG-116`/`BUG-112`, `BUG-117`;
   promote each to `done` once its QA gate is recorded.
3. **`BUG-098`** — P3 quick win: stop non-Ollama runs printing an Ollama probe
   failure (`boards/todo/BUG-098-...`).
4. **Agent-QA quick wins** — `INFRA-013` (stable/preview dry-run evidence),
   `INFRA-014` (rollback simulation), `BUG-110` (two-server sustained run),
   `DECISION-002` (code-location check).
5. **Clear the two fleet-sync blockers and rerun** — see Fleet Standards Sync
   below (`jasper` divergence and `j8rsxy` dirty worktree), then
   `standards-sync --apply-all` again; on this host
   `source ~/standards/opencode-config` (and `orti --stop && orti --start` if
   using the local Jasper model, to pick up `ctx 65536`).

## Fleet Standards Sync (2026-12-17 01:27 UTC)

- Local `standards-sync` fast-forwarded this checkout `9c8a8bb..18b7141`.
- `standards-sync --apply-all`: **4 pass, 5 skip, 2 blocker**.
  - Pass: `webapps`, `matrillobase1`, `matrillosub1`, `xp-farmer`.
  - Skip: `webappssub1`/`webappssub2` (disabled), `moldavite` (pending),
    `matrillosub2`/`panda-express` (unreachable).
  - **Blocker `jasper` — diverged `development`:** 9 local commits ahead (WSL
    lifecycle docs/utilities, OpenAI/key-render docs, preset/docs cards) and 19
    behind; overlapping files `AGENTS.md`, `docs/ai-provider-keys.md`,
    `utilities/llama-cpp-presets.json`. Commit `6c335d1` also mentions removed
    launcher aliases and needs rewriting to STD-234 before pushing. Resolve on
    Jasper with `git pull --rebase` (preserve WSL work; upstream already has
    the same OIZG/Jasper preset values) then push.
  - **Blocker `j8rsxy` — dirty checkout (clearable):** modified `docs/seedbed.md`,
    untracked Creator-documentation cards (`@cormachdn`, `@jjchee_`,
    `@tycoonzy`) and `.opencode/plans/`. The modified/untracked files are
    byte-identical to upstream commits `19991c4` and `b23fcdd`; only
    `.opencode/plans/` needs local exclusion or relocation before fast-forwarding.
- Session archive hook ran successfully: deployed archive package, indexed 5
  snapshots (217 session records), wrote hourly/daily perf rollups, kept 221
  raw snapshots.

## Best Next Step

- **Owner human gate** for SCOPE-020 -> DECISION-019; agent can meanwhile take
  the newly merged QA cards above, then **BUG-098** or the agent-QA quick wins.

## Completed

- **Standards launcher-alias audit (`STD-234`, `STD-235`, `STD-237`)**:
  canonical `ort`/`orti`/`ortii`; removed all other model-specific aliases,
  flags, env overrides, stale docs/utilities; renamed profile docs; fixed
  duplicate card ID; audited board cards and references in both repos.
- **Duplicate-ID audit cleanup** (`6714d94`): `BUG-116` ScopeMux map-build,
  `BUG-117` show-running-version, `BUG-118` held Anthropic empty-turn;
  archived duplicates `BUG-042`/`FEAT-099` annotated.
- **FEAT-099 / H-031 closeout** (`ca8a0ba`): implementation and QA complete;
  handoff archived; `BUG-077` closed.
- **H-032 ScopeMux work merged**: `BUG-116` + `BUG-112` in `qa`.
- **FEAT-101 merged** (`61f8e7a`) and **FEAT-102 merged** (`c79d37b`);
  telemetry ingest `STD-238` (`4088e89`, `18b7141`).
- **QA-lane audit** (2026-12-15): 18 done-but-unmoved cards promoted to `done`;
  full classification in `work-logs/2026-12-15-qa-lane-audit.md`.
- **BUG-111 child permission ask parity** (2026-12-15): merged in PR #276
  (`2cabd42`); all tests + `ort-qa.sh all` PASS; promoted `qa` -> `done`.
- **BUG-084 parity evaluation** (2026-12-15): QA pause checks PASS; card moved
  to `done`; follow-up **BUG-111** filed.
- **H-030 closeout** (`8bfc44a`), **H-028 QA + closeout** (`a29cee6`),
  **INFRA-019 fix** (`580100f`).
- **Revert declined + fully removed**, all tests + `ort-qa.sh all` PASS
  (`4eb4b43`, `0fe96c7`, `062f02a`).

## Next Agent Instructions

**Current state:** ORT `development` clean/pushed at `480d6ad`; standards
`development` clean at `19991c4` (includes `b23fcdd`); fleet sync last result
was 4 pass / 5 skip / 2 blockers with `j8rsxy` now clearable (dirty files match
upstream) and `jasper` still diverged.

**Start here:**
1. Read this file and `invariants/launcher-aliases.md` (`STD-234`).
2. On `j8rsxy`: handle `.opencode/plans/` (local exclude/relocate), then
   `git -C ~/standards reset --hard origin/development` (the dirty files are
   identical upstream) and sync.
3. On `jasper`: `cd ~/standards && git fetch origin && git rebase origin/development`.
   Preserve its 9 local WSL/docs commits; skip/drop redundant preset commit
   `97f1ea7` (upstream has those values); rewrite `6c335d1` docs to canonical
   `ort`/`orti`/`ortii` (`invariants/launcher-aliases.md`) before pushing.

**Verify:**
- `git -C ~/apps/opencode-modded-rust status -sb` → clean, up to date.
- `git -C ~/standards status -sb` → clean, up to date.
- `cd ~/standards && ./standards-sync --status-all` and `--apply-all` → 0 blocker
  (skips expected for disabled/pending/unreachable machines).
- For merged QA cards: run QA on `development`; promote to `done` only with
  recorded evidence.

**Known issues / gates:** owner gate `SCOPE-020` → `DECISION-019`; merged-build
QA pending for `FEAT-101`, `FEAT-102` (`STD-238` CaveHouse deploy/read),
`BUG-103`, `BUG-116`/`BUG-112`, `BUG-117`. Never re-add removed launcher
aliases, flags, env overrides, or old profile docs.

**Do not:** push `main`, discard Jasper WSL work, delete untracked files on
shared checkouts without owner direction, or claim fleet sync complete until
both blockers clear.

**References:** `next_steps/next-steps.md`, `STD-234`/`STD-237`,
`invariants/launcher-aliases.md`, `work-logs/2026-12-15-qa-lane-audit.md`,
`handoffs/H-032-scopemux-map-build-stall-handoff.md`,
`handoffs/archive/H-031-model-default-per-session-selection-handoff.md`.

## Offer

- Next up is the owner human gate; agent-side work is the merged-development QA
  list above, then `BUG-098` or the agent-QA quick wins.
