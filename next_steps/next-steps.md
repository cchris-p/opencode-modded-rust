# Where We Left Off - 2026-12-22

## Where We Left Off

`main` is `8f434a1` (`v0.1.27`, release PR #313 merged) and the immutable
`v0.1.27` release is published and fleet-deployed. `development` is synced at
`dde6eda` (includes post-release PR #297 `BUG-120` ScopeMux candidate
refinement and the H-035 QA closeout; version still `0.1.27`).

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
  `plugin response timeout`.
- Evaluation-track docs/skills and Raven-1 scaffolding already on `development`
  (`RESEARCH-011`, `EVAL-001`, `.opencode/skills/...`, `scripts/raven-1-pilot.py`,
  `wiki/agent-evaluation-strategy.md`, `wiki/capability-stewardship.md`).

`H-035` is `complete`; `SCOPE-024`, `SCOPE-025`, `SCOPE-026`, and `BUG-129` are
in `boards/done/` with recorded merged-development QA. PR #297 (`BUG-120`
candidate refinement) merged into `development` after `v0.1.27` and is not in
that release.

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
- `matrillosub1` ORT TUI/server instances on ports 3187 and 3188 were restarted
  on `v0.1.27`; old stuck plugin-host PIDs `461157`/`3821402` are gone and an
  OpenAI/Codex OAuth `gpt-6-astra` turn completed with `finish=stop`,
  `error=null`.
- Merged-development QA (`9badf86`) passed for `SCOPE-024..026` and `BUG-129`
  (unit tests, live ScopeMux telemetry/metadata, `debug perf` CLI smoke and
  session correlation, kill switch, no-text checks).

## Open Gates

- **`SCOPE-020`** (todo): owner-only live ScopeMux usage + QA sign-off; still
  in effect and blocks all `DECISION-*` implementation. Do not treat it as
  passed or advance `DECISION-*`.
- **`STD-246`** (standards, todo): archive ingest/query for retrieval telemetry
  fields and message metadata remains an external follow-up.
- **`FEAT-037`** live TUI QA remains pending on its card.

## Next Agent Instructions

**Current state:** `main` at `8f434a1` (`v0.1.27`), published and fleet-deployed;
`development` at `dde6eda` (post-release PR #297 + H-035 QA closeout);
`SCOPE-024..026` and `BUG-129` in `boards/done/`; `H-035` complete.

**Start here:** no remaining work for `H-035`. Next work is outside this
handoff: `SCOPE-020` owner live-usage/QA gate, standards-owned `STD-246`
archive ingest/query follow-up, and `FEAT-037` live TUI QA on its card.

**Verify:**
- `standards-deploy-ort-poll --status` shows `v0.1.27 8f434a1` with no failure.
- On active machines: `opencode-modded-rust version` is `0.1.27`;
  `opencode-modded-rust debug scopemux-queries` resolves a queries directory.
- `opencode-modded-rust debug perf` is read-only over the local JSONL store.

**Known issues:** hosted macOS release capacity cancellation; the `v0.1.27`
release workflow conclusion is `failure` only because `macos-15` was cancelled,
while the self-hosted fallback and `publish` succeeded. PR #297 landed after the
release and will ship in the next stable release.

**Do not:** push or merge to `main` directly; treat `SCOPE-020` as passed or
start `DECISION-*`; auto-promote `qa` cards without recorded QA.

**References:** `handoffs/H-035-scopemux-telemetry-negative-case-surfacing-and-evaluation-access-handoff.md`,
`boards/done/BUG-129-plugin-host-large-frame-deadlock.md`,
`boards/done/` cards `SCOPE-024..026`, `docs/release-deployment.md`,
`wiki/agent-evaluation-strategy.md`, `docs/opencode-cli.md`.

Earlier 2026-12-17 next-steps content is preserved in git history
(`01cf984` / `2286678`).
