# Where We Left Off - 2026-12-17 14:10 EST

## Where We Left Off

`development` has the reconciled 2026-12-17 work: PR #290 (`BUG-119` Sail
flex-only Qwen background Responses), PR #291 (`BUG-103`/`H-029`/`OPS-007`
closeout), PR #292 (`BUG-121` Continue resumes the last exited session), and
PR #293 (ScopeMux Sail QA docs/harness). Standards landed `OPS-007` live mb1
verification (`fd2c56c`) and the `ort-sail` launcher alias/docs/profile
(`6d82b53`, `STD-234` addendum). `main` remains `cd98299` (`v0.1.21`); a normal
release/deploy is still needed to carry these fixes to stable daily drivers.

`doing` has 1 active card. Lane counts on `development`: `todo=61`,
`refinement=8`, `doing=1`, `qa=97`, `hold=13`. `H-032` moved to
`handoffs/archive/` (`complete`); `H-029` and `H-031` are also archived.
`SCOPE-020` remains owner-gated: owner live QA on `mb1` with
`sail/Qwen/Qwen3.6-35B-A3B` (`qwen-sail-experiment`) logged ScopeMux on the
attached `@account.c` turn and filed `BUG-120` for no retrieval on text-only
prompts (no attached file seed).

## Needs Human Intervention

- **SCOPE-020** (todo): `attention: "Owner-only gate: live ScopeMux usage + explicit owner QA sign-off; also blocks all DECISION-* implementation until passed"` — paused. Live-usefulness pass needs either text-only retrieval (`BUG-120`) or an explicit owner decision that ScopeMux is file-seeded only.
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

- `doing`: 1 active card; inspect before starting new implementation work.
- `qa`: **97** cards. Newest merged cards and remaining gates:
  - **BUG-121** (P1, PR #292) — `ort --continue` skips live running sessions and
    resumes the newest exited root session (local + remote paths); tests passed.
    Remaining gate: live QA / promote from `qa`.
  - **BUG-119** (P1, PR #290) — Sail flex-only Qwen background Responses
    support; QA docs/profile/harness landed in PR #293 and `ort-sail` in
    standards `6d82b53`. Remaining gate: QA promotion.
  - **FEAT-101** (P1) — merged `61f8e7a`; live TUI QA recorded on the
    2,000-message fixture; card still in `qa` for owner/QA promotion.
  - **FEAT-102** (P2) — merged `c79d37b`; telemetry round-trip passed; remaining
    gate is `STD-238` CaveHouse deploy + fleet read check.
  - **BUG-116 / BUG-112** — merged with QA evidence; held in `qa` pending owner
    verification tied to `SCOPE-020`.
  - **BUG-113** (#287), **BUG-115** (#288), **BUG-117** (#261) — merged;
    merged-development QA pending.
  - **BUG-120** (todo) — ScopeMux retrieval skipped without an attached file;
    blocks a clean owner `SCOPE-020` usefulness pass unless owner scopes
    ScopeMux to file-seeded prompts.
  - Quick wins: `INFRA-013`, `INFRA-014`, `BUG-110`, `DECISION-002`.
- Cross-repo gates:
  - Standards **STD-238** — CaveHouse deployed archive + real fleet read check.
  - Fleet standards sync last run: **4 pass / 5 skip / 2 blockers**; `j8rsxy`
    dirty checkout clearable; `jasper` diverged (preserve WSL work, rebase,
    canonicalize aliases).

## Recommended Order

1. **Owner human gate: SCOPE-020 -> DECISION-019** — decide `BUG-120` scope
   (text-only retrieval vs file-seeded-only) and complete owner ScopeMux live
   sign-off; then cascade ScopeMux cards and unblock `DECISION-*`. Paused for
   owner only.
2. **Close newest merged `development` QA cards** — `BUG-121`, `BUG-119`,
   `FEAT-101`, `BUG-113`, `BUG-115`, `BUG-117`; then quick wins `INFRA-013`,
   `INFRA-014`, `BUG-110`, `DECISION-002`.
3. **Resolve cross-repo standards gates** — `STD-238` and `j8rsxy`/`jasper`
   fleet-sync blockers; `main` release/deploy when owner wants stable updated.
4. **BUG-114** (P2) — context overflow after reactive compaction on a long
   current-turn tool tail.
5. **BUG-098** (P3) — stop non-Ollama runs printing an Ollama probe failure.

## Best Next Step

- **Owner human gate (`SCOPE-020` -> `DECISION-019`)**: all agent-side self-QA
  and reconciliation is committed; only the owner decision/usage sign-off
  remains before `DECISION-*` work.

## Completed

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

## Offer

- I can execute the merged-development QA promotion batch (step 2) once
  approved. Owner gate step 1 stays paused for you.
