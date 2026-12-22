---
id: "BUG-128"
title: "ORT auto-compacts sessions and silently prunes tool results, violating the manual-only compaction invariant"
priority: "P0"
type: "bug"
area: "BUG"
spec: "invariants/coding-session-behavior.md"
status: "qa"
created: "2026-12-22"
updated: "2026-12-22"
---

# ORT auto-compacts sessions and silently prunes tool results

## Intake

- Source: owner report (live ORT sessions), confirmed in the ORT session database and
  deployed v0.1.25 source.
- Severity: P0 — silent loss/corruption of session working context. The owner states
  this is the strongest invariant: **ORT must never compact automatically, EVER.**
  Compaction is exclusively user-initiated via `/compact`.
- Reported: 2026-12-22
- Product: `opencode-modded-rust` (ORT session runtime / prompt loop / `LlmProcessor` /
  compaction engine)
- Stable release at report time: v0.1.25 (`fa20a8741ee6bfd28de0b377b7e336dd8ceebd9f`,
  `~/.local/share/ort/bin/current`).
- **Incident binary:** the affected port-3187 TUI/server was started at
  `2026-12-22 00:13:45 EST` while `current` still pointed at
  `a054332fd16f2fb0ad63ab36b9728e5deca0017c` (PR #307 merge of BUG-114). Stable
  v0.1.25 was installed and `current` switched at `00:13:49 EST`, four seconds
  later, but the already-running process kept mapping the `a054332` binary (verified
  with `lsof`: PIDs 67701/67819 still execute `.../bin/a054332.../opencode-modded-rust`).
  `a054332` contains the BUG-114 compaction changes (binary contains
  `tool result truncated by compaction`); `fa20a87` does not.

## Reproduction / evidence

Live database: `~/Library/Application Support/opencode-ort/opencode.db`.

1. Session `ses_40ba0f3ccbf6481ebcc6f59aec1d5ab5` (workspace
   `/Users/lapis/standards`, title begins `**Title:** TikTok “Card This” Link Request`)
   received repeated automatic compaction markers between `2026-12-22 05:14:51 UTC`
   and `2026-12-22 05:21:28 UTC`. Each marker is a `Compaction` part inserted by
   `compact_history`, including:
   - `Compacted 0 messages. Summary: ...` at `05:14:51 UTC` (only possible in the
     BUG-114 build; v0.1.25 `compact_history` returns `None` when `insert_at == 0`)
   - `Compacted 55 messages. Summary: ...` at `05:18:39 UTC`
   - `Compacted 60 messages. Summary: ...` at `05:19:16 UTC`
   - `Compacted 65 messages. Summary: ...` at `05:21:28 UTC`
   The session compacted 12 times in roughly seven minutes. This happened during a
   normal tool-use turn, not from any `/compact` command.
   - Before BUG-114, `token_usage_from_messages` read the wrong metadata keys
     (`tokens_input` etc.; runtime stores usage as `metadata.usage` / `message.usage`)
     and `should_compact` counted only `PartType::Text`, so proactive compaction
     stayed dormant in tool-heavy sessions. BUG-114 made usage accounting and
     tool-result char counting real, which woke the pre-existing auto-compaction path.
   - Once triggered, `compact_history` inserts a marker before the newest user prompt
     while the current-turn assistant/tool tail remains after it; the next step's
     `should_compact` still sees the oversized window, so it compacts again, and each
     insertion increments the message index before the prompt (55, 56, ..., 65).
2. Automatic tool-result pruning is also rewriting durable history on every completed
   turn. `[tool result compacted]` markers appear in many sessions, for example:
   - `ses_500720c85c8344319ef0f8e3c8a658d8`: 56 messages
   - `ses_4e30dc8f231345c697658d03a64ba178`: 339 messages
   - `ses_a23ddf1648bf4c8eb2fe54974f28429d`: 259 messages
   - `ses_7e2edad533ad4337b69418e8f706b226`: 137 messages
   - `ses_00895066f1834857922306f97f3cd3cb`: 100 messages

   This comes from `prune_after_loop`, which replaces `ToolResult` content with
   `[tool result compacted]\n` plus the first 200 chars at the end of every turn.

## Impact

- Long-running sessions silently lose history and tool results at arbitrary points
  during normal work. The transcript the model sees diverges from what the user
  believes is in the session.
- The heuristic summary keeps only ~500 chars of older text and inserts assistant
  messages mid-history; repeated automatic compactions can fire back-to-back, further
  corrupting the working context.
- Existing opt-out config cannot prevent it (see root cause), so there is no reliable
  workaround; the only safe posture is that automatic compaction must not exist.

## Root cause

Automatic compaction is hard-wired on in multiple independent paths, and configuration
is never consulted:

1. **Defaults are auto-on.**
   `crates/opencode-session/src/compaction.rs:34-42` defines
   `CompactionConfig::default()` with `auto: true` and `prune: true`.
   `is_overflow` returns true when `auto` is on (`compaction.rs:203-206`), and `prune`
   runs whenever `prune` is on (`compaction.rs:284-288`).
2. **Proactive compaction runs unconditionally before each step.**
   `crates/opencode-session/src/prompt.rs:1663-1687` calls `Self::should_compact(...)`
   on every prompt-loop step and, when true, calls `Self::trigger_compaction` ->
   `compact_history`, inserting a `Compaction` part. `should_compact`
   (`prompt.rs:3499-3521`) trips on either `CompactionEngine::is_overflow` with the
   default `auto: true` engine or a 200,000-character text/tool-result threshold.
   Because `LlmProcessor`/usage accounting now reads real streaming usage and tool
   results, this threshold stays tripped during ordinary long tool turns and can
   fire repeatedly.
3. **Reactive compaction runs automatically on provider overflow.**
   `crates/opencode-session/src/prompt.rs:1754-1790` catches provider context-overflow
   errors, calls `Self::reactive_compact` -> `compact_history` automatically, and
   retries once. It has no opt-in gate and no config check.
4. **Tool-result pruning is automatic on every completed turn.**
   `crates/opencode-session/src/prompt.rs:2361` calls `Self::prune_after_loop(session)`
   unconditionally at the end of every prompt run; `prune_after_loop`
   (`prompt.rs:3811-3865`) constructs another `CompactionConfig::default()` engine and
   rewrites older tool-result content to `[tool result compacted] ...`.
5. **`LlmProcessor` has a third automatic compaction trigger.**
   `crates/opencode-session/src/llm.rs:192` creates
   `CompactionEngine::new(CompactionConfig::default())`; at
   `llm.rs:583-588` it sets `needs_compaction`, and at `llm.rs:296-298` it returns
   `ProcessResult::Compact`, the automatic-compaction signal.
6. **The existing opt-out config/env flags are parsed but never wired into the
   runtime.**
   `crates/opencode-config/src/schema.rs:760-768` defines `compaction.auto` /
   `compaction.prune`, and `crates/opencode-config/src/loader.rs:1554-1562` handles
   `OPENCODE_DISABLE_AUTOCOMPACT` / `OPENCODE_DISABLE_PRUNE`. A repository-wide search
   of `crates/` shows no runtime consumer of `config.compaction`; `prompt.rs` and
   `llm.rs` always construct `CompactionConfig::default()` directly. Setting the
   config or env variable therefore has no effect on the behavior above.

## Required change

Codify and enforce the invariant, then remove the automatic paths:

1. **Record the invariant in the repo.**
   Add an explicit bullet to `invariants/coding-session-behavior.md` (and/or
   `invariants/context.md`) stating:

   > Session compaction is exclusively user-initiated via `/compact`. ORT must never
   > compact automatically for any reason — not proactively on token/char thresholds,
   > not reactively on provider overflow, and not by silently pruning tool results.
   > This is an unconditional invariant, not a configurable default.

2. **Make `CompactionConfig::default()` safe:**
   `auto: false` and `prune: false` in `crates/opencode-session/src/compaction.rs`.
   Automatic compaction must not be possible by default.
3. **Remove/gate every automatic trigger so it can never run:**
   - Delete or unconditionally disable the proactive `should_compact` /
     `trigger_compaction` block in the prompt loop (`prompt.rs:1663-1687`).
   - Remove automatic reactive compaction from the provider-overflow error branch
     (`prompt.rs:1754-1790`). On overflow, return a clear terminal error that tells
     the user to run `/compact` (or start a new session); do not mutate session
     history or retry with an inserted compaction marker.
   - Remove the automatic `prune_after_loop` call (`prompt.rs:2361`) and automatic
     tool-result rewriting; session history must not be silently altered after a turn.
   - Remove the `needs_compaction` / `ProcessResult::Compact` automatic path in
     `llm.rs` (or make it permanently unreachable and delete the dead code).
   - Do not allow `compaction.auto: true` (config) or any env var to re-enable
     automatic compaction. The invariant is unconditional; keep config fields
     parse-compatible only if needed for existing configs, but they must be inert
     (optionally warn once that auto-compaction is unsupported).
4. **Preserve manual `/compact`:**
   `POST /session/{id}/compaction` -> `compact_session_history` must keep working
   and remain the only way compaction is triggered. Manual compaction may still use
   the compaction kernel/trim behavior; it must only run on explicit user request.
5. **Reconcile overlapping cards/handoff:**
   `BUG-114`, `BUG-125`, `BUG-126`, `BUG-127`, and `H-034` assumed automatic
   compaction is an acceptable recovery mechanism. Update their notes/acceptance
   criteria where they conflict: overflow recovery must be manual (`/compact`) or a
   truthful non-mutating terminal error, never automatic compaction. Coordinate edits
   to `crates/opencode-session/src/prompt.rs` sequentially.

## Acceptance criteria

- Fresh long session with large tool outputs: no `Compaction` part is ever inserted
  automatically; `time_compacting` stays unset unless `/compact` is invoked.
- No `[tool result compacted]` markers are ever written by normal prompt-loop
  completion; `prune_after_loop` no longer mutates session tool results automatically.
- A provider context-overflow error does not auto-compact or insert a compaction
  marker; the turn ends with an actionable error directing the user to `/compact` (or
  a new session) and the existing history stays intact.
- `CompactionConfig::default()` has `auto == false` and `prune == false`; with
  `compaction.auto: true` in config or env flags set, no automatic compaction occurs.
- Manual `/compact` still compacts and returns the expected summary/response.
- Regression tests cover:
  - default config disables auto/prune;
  - prompt loop over a long history does not insert a `Compaction` part;
  - provider overflow path does not compact or retry automatically;
  - end-of-turn does not prune/rewrite `ToolResult` content;
  - manual `compact_session_history` still runs.
- Update existing tests that asserted automatic compaction behavior
  (`should_compact_reads_streaming_usage_metadata`,
  `should_compact_counts_tool_result_content`,
  `reactive_compact_*`, `prune_after_loop_compacts_large_old_tool_results`,
  etc.) to assert the new invariant instead.
- Verification run and recorded on the card: `cargo fmt --all --check`,
  `cargo clippy` for touched crates, targeted `cargo test -p opencode-session`,
  `cargo test -p opencode-server`, and a live ORT session check showing no automatic
  compaction/pruning.

## Release / deploy requirement

This is an urgent production fix: merge the fix PR to `development`, bump the version
(0.1.25 -> 0.1.26), open the `development -> main` release PR, merge once required
checks and the owner gate are satisfied (owner has instructed immediate production
deployment for this specific fix), then confirm the release workflow publishes and the
fleet deploy poller installs and verifies the new revision on all active machines.

## Implementation (2026-12-22)

- PR: https://github.com/cchris-p/opencode-modded-rust/pull/308
- `invariants/coding-session-behavior.md`: codified the unconditional manual-only
  compaction invariant (user-initiated `/compact` only; no proactive threshold,
  reactive overflow compaction, or silent tool-result pruning).
- `crates/opencode-session/src/compaction.rs`: `CompactionConfig::default()` now
  has `auto: false`, `prune: false`; default engine tests assert overflow/prune
  are disabled.
- `crates/opencode-session/src/prompt.rs`: removed the proactive
  `should_compact`/`trigger_compaction` loop block, removed reactive overflow
  compaction/retry, removed end-of-turn `prune_after_loop` rewriting, and
  deleted the unused auto-compaction helpers. Provider overflows now return a
  terminal actionable error telling the user to run `/compact` or start a new
  session without mutating history. Manual `compact_session_history` /
  `POST /session/{id}/compaction` is preserved as the only compaction path.
- `crates/opencode-session/src/llm.rs`: removed `needs_compaction`,
  `ProcessResult::Compact`, the compaction engine/model-limit auto path, and
  the dead overflow helpers.
- `crates/opencode-config/src/loader.rs`: `compaction.auto`/`compaction.prune`
  and `OPENCODE_DISABLE_AUTOCOMPACT`/`OPENCODE_DISABLE_PRUNE` remain
  parse-compatible but are forced inert (`false`) with a deprecation warning.
- `crates/opencode-server/src/routes.rs`: updated route comments and added a
  manual `/compact` route test.
- Reconciled BUG-114, BUG-125, BUG-126, BUG-127, and H-034 with the manual-only
  invariant.

## Verification (2026-12-22)

- `cargo fmt --all --check`: pass.
- `cargo clippy -p opencode-session -p opencode-config -p opencode-server
  -p opencode-tui -p opencode-provider --all-targets`: pass (pre-existing
  warnings only; our new test warnings cleaned).
- `cargo test -p opencode-session`: all new/regression tests pass; full suite
  has 2 pre-existing `instruction::tests::test_find_up_*` failures reproduced on
  unmodified `origin/development`. Running the suite excluding those two
  baseline failures: 212 + 3 + 11 passed.
  - New/updated tests: default auto/prune false; long prompt loop inserts no
    Compaction part; provider overflow does not auto-compact/retry; end-of-turn
    does not rewrite ToolResult; manual compact still works (history, pending
    prompt, tail trim, server route).
- `cargo test -p opencode-server`: 115 + 3 passed.
- `cargo test -p opencode-config`: 79 + 5 passed.
- Built `target/debug/opencode-modded-rust` with the current native ScopeMux
  bundle (`ensure-native-artifacts.sh`).
- Live ORT long-session check (isolated HOME, built binary, mock provider, 5
  turns x 12,000-char prompts with 49,001-char bash tool results = >200k chars /
  >5 tool results): `messages=20 assistant_done=5 compaction_hits=0
  tool_result_compacted_markers=0 tool_lengths=[49001, 49001, 49001, 49001,
  49001]`; manual `POST /session/{id}/compaction` still returned
  `{"compacted":true,"success":true,...}` and inserted the Compaction marker.

## Release and fleet deploy (2026-12-22)

- Fix PR #308 merged to `development` (`66bf91c`); release PR #309 merged to
  `main` (`bf401e2ae5b5542faa08e9e29b85cccb9fbe8b1d`).
- GitHub release `v0.1.26` published `2026-12-22T07:26:42Z` with darwin-aarch64
  and linux-x86_64 CLI tarballs, native bundles, checksums, and
  `release-manifest.json`. Release workflow run `50996112692` shows overall
  failure only because the hosted `macos-15` job was cancelled after not being
  acquired; `build (macos-oizg fallback)` and `publish` both succeeded.
- `matrillobase1` deploy poller state: `v0.1.26 bf401e2ae5b5542faa08e9e29b85cccb9fbe8b1d`;
  paused: no; last failure: none.
- Latest deploy report
  (`/home/matrillo/.local/share/ort/deploy-reports/standards-deploy-ort-20261222T073002Z.tsv`):
  - verified `ok`: `jasper`, `webapps`, `matrillobase1`, `matrillosub1`, `j8rsxy`
  - unreachable / skipped (active): `matrillosub2`, `xp-farmer`, `panda-express`
  - inactive/disabled/pending: `webappssub1`, `webappssub2`, `moldavite`
- Local Mac `~/.local/share/ort/bin/current` -> `bf401e2...`; `version` reports
  `0.1.26`. Already-running TUI servers still map older binaries until restarted.

## Disposition

Implemented, verified, released as `v0.1.26` (`bf401e2`), and deployed to the
reachable active fleet. Remaining gates: (1) retry deploy to the three active
hosts that were unreachable (`matrillosub2`, `xp-farmer`, `panda-express`);
(2) restart already-running ORT TUI/servers so they load `0.1.26`; (3) owner QA
check before promoting from `qa` to `done`.
