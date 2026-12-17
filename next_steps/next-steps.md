# Where We Left Off - 2026-12-17 18:01 EST

## Where We Left Off

`development` is synced at `2286678`; `main` is `c33a4fd` (`v0.1.22`, release PR #298). `v0.1.22`
was published and deployed to the active fleet; see Completed. This checkout's local stable
binary is still `v0.1.21` so the in-product update to `v0.1.22` can be exercised. Recent merged work includes `BUG-103`/`H-029`/`OPS-007`
closeout (PR #291), `BUG-121` Continue last-exited fix (PR #292), `BUG-119` Sail
flex-only Qwen background Responses (PR #290), ScopeMux Sail QA docs/harness
(PR #293), `FEAT-099`/`H-031` closeout, `H-032` ScopeMux work (`BUG-116`/`BUG-112`),
`FEAT-101` paged transcript loading (`61f8e7a`), and `FEAT-102` telemetry (`c79d37b`).
`H-032`, `H-029`, and `H-031` are complete and archived.

Lane counts on `development`: `todo=59`, `refinement=7`, `doing=0`, `qa=89`,
`hold=13`, `done=198`. `doing` is empty. This pass closed the approved merged-development QA
batch: 8 cards promoted `qa -> done` with recorded evidence (`FEAT-101`,
`BUG-113`, `BUG-115`, `BUG-117`, `DECISION-002`, `INFRA-013`, `INFRA-014`,
`BUG-110`), refreshed `docs/decision-inventory.md` code references, filed
**BUG-122** for the post-update dialog/same-version offer, and merged its fix
via PR #295 (`a321971`); BUG-122 is now in `qa`. ScopeMux text-only retrieval
(BUG-120) was implemented and merged via PR #296 (`74102b5`) with merged-development QA passed; BUG-120 is `done`.

## Needs Human Intervention

- **SCOPE-020** (todo): `attention: "Owner-only gate: live ScopeMux usage + explicit owner QA sign-off; also blocks all DECISION-* implementation until passed"` — paused. Owner live QA on `mb1` with `sail/Qwen/Qwen3.6-35B-A3B` (`qwen-sail-experiment`) logged ScopeMux on the attached `@account.c` turn; the text-only gap it found (**BUG-120**) is fixed and verified in PR #296 (`74102b5`).
- **DECISION-019** (todo): `attention: "Owner-only confirmation gate; blocked by SCOPE-020; blocks all DECISION-* implementation"` — paused.
- **FEAT-082** (hold): §2/§3 need a refinement pass. Do not start §2.
- **H-025** (handoff, `needs_human`): owner-only ScopeMux gate (`SCOPE-020` -> `DECISION-019`) — blocked.
- **H-023** (handoff): partial — `DECISION-018` blocked on decision-layer substrate; `FEAT-082` §2-3 blocked on `STD-047`.
- **BUG-118** (hold): held/not pursued (Anthropic empty-assistant-turn 400 wedge).
- **STD-178** (standards hold): duplicate-ID root cause; accepted owner disposition is do not implement unless reversed.

## Stale Handoffs

- `H-032`, `H-029`, and `H-031` are complete and archived; no archive-ready
  handoffs remain.
- **H-023** (boards-workflow streamlining): `partial` — `FEAT-082` §2-3 on hold
  and `DECISION-018` blocked on the decision substrate.
- **H-025** (decision-layer readiness): `not-started`, `needs_human`.

## Doing Review

- `doing`: empty.
- `qa`: **89** cards. Newest merged cards and remaining gates:
  - **BUG-121** (P1, PR #292) — `ort --continue` skips live running sessions and
    resumes the newest exited root session; tests passed. Remaining gate: live QA
    / promote from `qa`.
  - **BUG-119** (P1, PR #290) — Sail flex-only Qwen background Responses support;
    QA docs/profile/harness landed in PR #293 and `ort-sail` in standards
    `6d82b53`. Remaining gate: QA promotion.
  - **FEAT-102** (P2) — merged `c79d37b`; telemetry round-trip passed; remaining
    gate is `STD-238` CaveHouse deploy + fleet read check.
  - **BUG-116 / BUG-112** — merged with QA evidence; held in `qa` pending owner
    verification tied to `SCOPE-020`.
  - **FEAT-091** (P3) — footer session-id / header token + `tok/s` readout.
    Owner QA found the header token-consumption and `tok/s` readout missing after
    `FEAT-101` moved the TUI to paged messages; the regression is recorded on
    **FEAT-091** in `qa` and fixed on `development` by `539f9e9`
    (`fix(FEAT-101): preserve message usage across paged transcripts`).
    That fix is in `main`/`v0.1.22` (`539f9e9`), shipped in the release; card remains `qa`
    for verification/promotion.
  - **BUG-122** (P2, PR #295) — update dialog stale post-install state and
    same-version stable offer fixed in `a321971` and shipped in `v0.1.22`; card is in
    `qa` awaiting owner QA, with this checkout's `v0.1.21 -> v0.1.22` upgrade as a
    direct test (`boards/qa/BUG-122-update-dialog-persists-after-update.md`).
  - **FEAT-103** (qa) — prompt input pinned to the bottom and `Ctrl+T` visibility;
    shipped in `v0.1.22` (`e7c291f`), awaiting QA/promotion
    (`boards/qa/Pin the prompt input box to the bottom of the session viewport.md`).
  - Quick wins `INFRA-013`, `INFRA-014`, `BUG-110`, `DECISION-002` are closed
    (`done`) in this pass.
- Cross-repo gates:
  - Standards **STD-238** — CaveHouse deployed archive + real fleet read check.
  - Fleet standards sync last run: **4 pass / 5 skip / 2 blockers**; `j8rsxy`
    dirty checkout clearable; `jasper` diverged (preserve WSL work, rebase,
    canonicalize aliases).
  - `v0.1.22` release/deploy completed; active machines verified, unreachable
    active machines skipped (`matrillosub2`, `panda-express`), inactive machines
    skipped (`webappssub1`, `webappssub2`, `moldavite`).

## Recommended Order

1. **Close remaining merged `development` QA cards** — `BUG-121`, `BUG-119`,
   `BUG-122`, `FEAT-102` (with `STD-238` CaveHouse gate), `BUG-116`/`BUG-112`
   (owner verification under `SCOPE-020`), and verify/promote **FEAT-091** once
   owner confirms the `539f9e9` tok/s fix on a development build.
2. **Resolve cross-repo standards gates** — `STD-238` and `j8rsxy`/`jasper`
   fleet-sync blockers; next stable release only when owner asks.
3. **BUG-114** (P2) — context overflow after reactive compaction on a long
   current-turn tool tail.
4. **BUG-098** (P3) — stop non-Ollama runs printing an Ollama probe failure [quick win].

## Best Next Step

- **Close remaining merged `development` QA cards**: `BUG-121`, `BUG-119`,
  `BUG-122`, `FEAT-102`, and verify the `539f9e9` tok/s regression fix on
  `FEAT-091`.

## Completed

- **2026-12-17 QA closeout pass**: promoted `FEAT-101` (owner direction),
  `BUG-115` and `BUG-117` (owner confirmed working; token regression traced to
  `FEAT-101` usage path, tracked on `FEAT-091`), `BUG-113` (live queue-steer QA:
  transcript once, provider marker once), `DECISION-002` (22 code refs resolve,
  0 out-of-range, symbols refreshed, no invented class), `INFRA-013` (stable v*
  vs preview channel dry-run and stable non-movement), `INFRA-014` (local failed
  canary install rolled back to previous rev), `BUG-110` (30s two-server shared-DB
  run, 566 prompts, zero sync errors) to `done`. Filed `BUG-122`.
- **BUG-120 ScopeMux text-only retrieval (PR #296, `74102b5`)**: implemented
  text-only ScopeMux activation (prompt objective, language-bound filtering,
  ranked search terms, extended QA harness), merged and verified on merged
  `development` (`ort-qa.sh all` 16 checks pass; file-seeded, text-only,
  generic, forced-fallback, and synthetic `c-alpha-bank` prompt all PASS).
  Card promoted to `done`.
- **Release v0.1.22 (PR #298, merge `c33a4fd`)**: bumped workspace version to
  `0.1.22` (`e1fec7d`), merged `development` to `main` (with `main` merged back into
  `development` at `f5a8c2f`/`2286678`), published immutable `v0.1.22` assets and
  `release-manifest.json` (`queries_key=73aa2ff86776cc85`, scopemux pin
  `b116e1e876088958128b07d23f3822ae7a8b1f5c`). Hosted macOS was cancelled by
  runner capacity; the `macos-oizg` fallback and `publish` succeeded.
- **v0.1.22 fleet deploy (2026-12-17T22:15:10Z)**: report
  `standards-deploy-ort-20261217T221510Z.tsv`; verified `v0.1.22` (`c33a4fd`) on
  `jasper`, `webapps`, `matrillobase1`, `matrillosub1`, `j8rsxy`, `xp-farmer`;
  skipped unreachable active `matrillosub2`/`panda-express` and inactive
  `webappssub1`/`webappssub2`/`moldavite`. Post-deploy check on `matrillobase1`:
  `opencode-modded-rust 0.1.22`, `debug scopemux-queries` resolves
  `/home/matrillo/.cache/opencode/scopemux/queries/73aa2ff86776cc85`.
- **Reconciled 2026-12-17**: `BUG-103`/`H-029`/`OPS-007` (PR #291, standards
  `fd2c56c`); `BUG-121` Continue last-exited fix (PR #292); `BUG-119` Sail
  flex-only Qwen background Responses (PR #290); ScopeMux Sail QA docs/harness
  (PR #293); `ort-sail` standards alias/docs/profile (`6d82b53`); `H-032`
  handoff archived as `complete`; `BUG-120` filed for the no-attachment
  ScopeMux gap.
- **H-029 / BUG-103 / OPS-007 live mb1 QA**: `ort-session-3189.scope`
  (`MemoryMax=8589934592`, `MemorySwapMax=0`) contained a >8 GiB allocation
  with `CONSTRAINT_MEMCG` OOM in scope, no global OOM, services survived, TUI
  printed `ort --session ses_ae2dfe8ac078427caa3005bfdaa3916b`, transcript
  persisted, no orphan plugin-host.

## Next Agent Instructions

**Current state:** `development` is clean and synced at `2286678`; `main` is `c33a4fd`
(`v0.1.22`, PR #298). `v0.1.22` is published and fleet-deployed; `BUG-120` is done,
while `BUG-121`, `BUG-119`, `BUG-122`, `FEAT-103`, `FEAT-102`, and `FEAT-091` remain in
`qa` pending owner QA/promotion. Lane counts: `todo=59`, `refinement=7`, `doing=0`,
`qa=89`, `done=198`, `hold=13`.

**Start here:** read this report, then the `qa` cards `BUG-122`, `BUG-121`, `BUG-119`,
`FEAT-103`, `FEAT-102`, and `FEAT-091` under `boards/qa/`.

**Verify:**
- On a managed host: `opencode-modded-rust --version` is `0.1.22`;
  `opencode-modded-rust debug scopemux-queries` resolves a queries directory.
- On the deploy control host (`matrillobase1`):
  `~/standards/utilities/standards-deploy-ort-poll --status` shows `v0.1.22` and no
  failure.
- ScopeMux live QA (if needed): `scripts/scopemux-qa-server.sh --binary <built-binary> --workspace ~/worktrees/scopemux-qa --port 4096` then
  `scripts/scopemux-qa-check.sh --url http://127.0.0.1:4096 --workspace ~/worktrees/scopemux-qa --expect scopemux --text-only`;
  full suite `QA_BIN=<binary> scripts/qa/ort-qa.sh all`.
- On this checkout host stable is still `v0.1.21`; `~/standards/utilities/ort-install --dry-run`
  reports update to `c33a4fd` (`v0.1.22`), useful for `BUG-122` update-dialog QA.

**Known issues:** hosted `macos-15` release job was cancelled by runner availability;
`macos-oizg` fallback succeeded and `publish` succeeded. Active fleet machines
`matrillosub2` and `panda-express` were unreachable and skipped during deploy; inactive
`webappssub1`/`webappssub2`/`moldavite` were skipped. `FEAT-091` tracks the already-shipped
`FEAT-101` usage/tok/s readout fix (`539f9e9`) and still needs verification/promotion.

**Gates:** owner QA/promotion for `v0.1.22` cards; `FEAT-102` also needs `STD-238` CaveHouse
deploy/read check; `BUG-116`/`BUG-112` have QA evidence but await owner verification;
`SCOPE-020` remains owner-gated (do not raise sign-off or auto-advance `DECISION-*`).
Fleet standards-sync blockers: `j8rsxy` dirty checkout and `jasper` divergence.

**Do not:** push/merge to `main` without explicit owner confirmation for that release;
auto-promote `qa` cards without recorded QA/owner direction; delete unrelated branches;
run disruptive checks against unowned production hosts.

**References:** `boards/done/BUG-120-scopemux-skipped-without-attached-files.md`,
`work-logs/2026-12-17-scope-020-self-qa.md`, `docs/release-deployment.md`,
`docs/provider-setup.md`, `wiki/workspace-intelligence.md`,
`invariants/workspace-intelligence.md`,
`handoffs/archive/H-029-session-resource-containment-handoff.md`,
`handoffs/archive/H-032-scopemux-map-build-stall-handoff.md`.

## Offer

- No open agent work is pending; next action awaits owner QA on `v0.1.22` cards and
  explicit release/standards decisions.
