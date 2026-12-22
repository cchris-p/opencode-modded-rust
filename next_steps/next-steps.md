# Where We Left Off - 2026-12-22

## Where We Left Off

`main` is `8f434a1` (`v0.1.27`, release PR #313 merged) and the immutable
`v0.1.27` release is published and fleet-deployed. `development` is synced at
`9badf86` (includes post-release PR #297 `BUG-120` ScopeMux text-only retrieval;
version still `0.1.27`).

`v0.1.27` range:
- **#311** `SCOPE-024` / `SCOPE-025` — ScopeMux telemetry negative-case
  coverage (`retrieval_skip_reason`, explicit `provider_unavailable`,
  `no_matches`, preserved `stale_map` + freshness) and transcript message
  metadata provenance for matched-profile turns, including skipped/failed
  retrieval.
- **#312** `SCOPE-026` — read-only local `opencode-modded-rust debug perf`
  query/summary surface over the perf JSONL store (`summary|json|jsonl`,
  session/retrieval filters, `--since`).
- **#310** `FEAT-037` — prompt-history parity: durable vanilla-compatible JSONL
  history with legacy migration, Ctrl+C/Clear draft retention, Ctrl+U, and
  slash-command history/hints.
- **#314** `BUG-129` — plugin-host Content-Length stdin frame buffering fix for
  large frames; fixes OpenAI/Codex OAuth prompts timing out after 30s as
  `plugin response timeout`; card in `qa`.
- Evaluation-track docs/skills and Raven-1 scaffolding already on `development`
  (`RESEARCH-011`, `EVAL-001`, `.opencode/skills/...`, `scripts/raven-1-pilot.py`,
  `wiki/agent-evaluation-strategy.md`, `wiki/capability-stewardship.md`).

`H-035` is `complete`; `SCOPE-024`, `SCOPE-025`, and `SCOPE-026` are in
`boards/qa/` with implementation evidence. `BUG-129` is in `boards/qa/` with
deployed-host framing verification and a live-session restart QA gate.

## Deployment Evidence

- `v0.1.27` release published `2026-12-22T15:26:30Z` from `main` commit
  `8f434a15eaf3c56f2f9f17cddbf312004d2ba2d0`; Linux + macOS assets, checksums,
  and `release-manifest.json` verified. Hosted `macos-15` was cancelled for
  capacity; the self-hosted `macos-oizg` fallback built and `publish` succeeded.
- Fleet deploy report:
  `standards-deploy-ort-20261222T152715Z.tsv`; verified at `8f434a1` on
  `jasper`, `webapps`, `matrillobase1`, `matrillosub1`, and `j8rsxy`.
  Unreachable active machines skipped: `matrillosub2`, `xp-farmer`,
  `panda-express`; inactive skipped: `webappssub1`, `webappssub2`, `moldavite`.
- `matrillosub1`: `opencode-modded-rust version` -> `0.1.27`; `bin/current` ->
  `8f434a1`; `.cache/opencode/plugin-host.ts` now contains the buffered
  `stdinWaiters` reader; direct harness passed 10 KB and 200 KB frames against
  the cached deployed host script.

## Open Gates

- **BUG-129 live QA:** restart the existing `matrillosub1` ORT server/TUI
  associated with `ses_7ea97a6ae4ba4744b4da8d2bfba0c436` (or any server still
  running the pre-fix `plugin-host.ts`; stuck children `461157`/`3821402` remain
  at ~100% CPU until restart) and confirm an OpenAI/Codex `gpt-6-astra` turn
  succeeds. Card stays in `qa` until that confirmation.
- **Post-merge QA:** `SCOPE-024..026` are in `qa` on `development`; verify the
  emitted telemetry/transcript metadata and the read-only `debug perf` command
  on the merged build.
- **`BUG-120`** (PR #297 merged after `v0.1.27` into `development`): post-merge
  QA remains; not in `v0.1.27`.
- **`SCOPE-020`** (todo): owner-only live ScopeMux usage + QA sign-off; still
  in effect and blocks all `DECISION-*` implementation. Do not treat it as
  passed or advance `DECISION-*`.
- **`STD-246`** (standards, todo): archive ingest/query for retrieval telemetry
  fields and message metadata remains an external follow-up.
- **`FEAT-037`** live TUI QA remains pending on its card.

## Next Agent Instructions

**Current state:** `main` at `8f434a1` (`v0.1.27`), published and fleet-deployed;
`development` at `9badf86` (post-release PR #297); `SCOPE-024..026` and
`BUG-129` in `qa`; `H-035` complete.

**Start here:** finish the scheduled post-merge QA on `development`:
- `SCOPE-024..026` (includes read-only `opencode-modded-rust debug perf` smoke);
- `BUG-129` live OpenAI/Codex turn after restarting the old server/plugin-host
  children on `matrillosub1`;
- then `BUG-120` from PR #297.

**Verify:**
- `gh pr checks 313` is historical; `Release` run `51089630578` published
  `v0.1.27` successfully despite the cancelled hosted macOS leg (fallback job
  and `publish` succeeded).
- `standards-deploy-ort-poll --status` shows `v0.1.27 8f434a1` with no failure.
- On active machines: `opencode-modded-rust version` is `0.1.27`;
  `opencode-modded-rust debug scopemux-queries` resolves a queries directory.

**Known issues:** hosted macOS release capacity cancellation; existing ORT
server/TUI processes started on the pre-fix binaries must restart to pick up
the new `plugin-host.ts`; pre-existing stuck `plugin-host.ts` children
(`461157`, `3821402` on `matrillosub1`) remain until their servers restart.

**Do not:** push or merge to `main` directly; treat `SCOPE-020` as passed or
start `DECISION-*`; auto-promote `qa` cards without recorded QA.

**References:** `handoffs/H-035-scopemux-telemetry-negative-case-surfacing-and-evaluation-access-handoff.md`,
`boards/qa/BUG-129-plugin-host-large-frame-deadlock.md`,
`boards/qa/` cards `SCOPE-024..026`, `docs/release-deployment.md`,
`wiki/agent-evaluation-strategy.md`, `docs/opencode-cli.md`.

Earlier 2026-12-17 next-steps content is preserved in git history
(`01cf984` / `2286678`).
