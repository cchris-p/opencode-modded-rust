# Where We Left Off - 2026-12-22

## Where We Left Off

`development` is clean and synced with `origin/development` (content `d99b6e2`; version bump `c4dc9ed`; `main` synced in for the release PR; workspace version bumped
`0.1.26 -> 0.1.27`); `main` remains `bf401e2` (`v0.1.26`, release PR #309).
Production deploy PR **#313** (`development -> main`, "Release v0.1.27:
ScopeMux telemetry coverage, debug perf, and prompt history") is open,
mergeable, and awaits **explicit owner approval for this specific release**
before merge; required checks passed before the final docs/sync commits and
are re-running on the current tip.

What is in the PR #313 range:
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
- **#314** `BUG-129` — plugin-host Content-Length frame buffering for large
  frames so OpenAI/Codex OAuth requests stop timing out; card is in `qa`.
- Evaluation-track docs/skills and Raven-1 scaffolding already on `development`
  (`RESEARCH-011`, `EVAL-001`, `.opencode/skills/...`, `scripts/raven-1-pilot.py`,
  `wiki/agent-evaluation-strategy.md`, `wiki/capability-stewardship.md`).

`H-035` is `complete`; `SCOPE-024`, `SCOPE-025`, and `SCOPE-026` moved to
`boards/qa/` with implementation evidence. Lane counts: `todo=73`,
`refinement=7`, `doing=0`, `qa=100`, `done=198`, `hold=13`.

## Open Gates

- **Owner release gate:** explicit approval is required before merging PR #313
  and deploying `v0.1.27`.
- **Post-merge QA:** `SCOPE-024..026` are in `qa` on `development`; verify the
  emitted telemetry/transcript metadata and the read-only `debug perf` command
  on the merged build.
- **`SCOPE-020`** (todo): owner-only live ScopeMux usage + QA sign-off; still
  in effect and blocks all `DECISION-*` implementation. Do not treat it as
  passed or advance `DECISION-*`.
- **`STD-246`** (standards, todo): archive ingest/query for the new retrieval
  telemetry fields and message metadata remains an external follow-up.
- **`FEAT-037`** live TUI QA remains pending on its card.
- **Known issue:** the `Native artifacts` preview workflow's macOS job was
  cancelled on the `development` push `c4dc9ed` (hosted runner capacity); CI and
  PR #313 Main gate are green.

## Next Agent Instructions

**Current state:** `development` clean/synced with `origin/development` (content `d99b6e2`); PR #313 open to `main`, CI re-running after the sync/docs commits, and
awaiting owner approval; `SCOPE-024..026` in `qa`; `H-035` complete.

**Start here:** read PR #313
(https://github.com/cchris-p/opencode-modded-rust/pull/313) and ask the owner
for explicit approval for the `v0.1.27` release if it is not already recorded.
If approved and checks are green, merge PR #313.

**Verify:**
- Before merge: `gh pr checks 313` and
  `gh pr view 313 --json state,mergeable`.
- After merge: watch the `Release` workflow on `main`; confirm the `v0.1.27`
  manifest, assets, and checksums (`docs/release-deployment.md`).
- Monitor `matrillobase1` deploy poller (`standards-deploy-ort-poll --status`)
  and verify active machines with `opencode-modded-rust version` and
  `opencode-modded-rust debug scopemux-queries`.
- Run post-merge QA for `SCOPE-024..026`, including a read-only
  `opencode-modded-rust debug perf` smoke against a local JSONL store.

**Known issues:** native-artifacts preview macOS job cancelled on push
`c4dc9ed` (runner capacity). Existing ORT server/TUI on port 3187 was not
started by this session and was left running.

**Gates:** owner approval for PR #313; post-merge QA of `SCOPE-024..026`;
`SCOPE-020` owner gate; external `STD-246`; `FEAT-037` live TUI QA.

**Do not:** merge PR #313 without explicit owner approval for this release;
push or merge to `main` directly; promote `SCOPE-020` or start `DECISION-*`;
auto-promote `qa` cards without recorded QA.

**References:** `handoffs/H-035-scopemux-telemetry-negative-case-surfacing-and-evaluation-access-handoff.md`,
`boards/qa/Surface negative and silent retrieval outcomes in performance telemetry.md`,
`boards/qa/Record negative and skipped retrieval provenance on transcript messages.md`,
`boards/qa/Add a local read-only performance telemetry query surface for ScopeMux evaluation.md`,
`docs/release-deployment.md`, `wiki/agent-evaluation-strategy.md`,
`docs/opencode-cli.md`.

Earlier 2026-12-17 next-steps content is preserved in git history
(`01cf984` / `2286678`).
