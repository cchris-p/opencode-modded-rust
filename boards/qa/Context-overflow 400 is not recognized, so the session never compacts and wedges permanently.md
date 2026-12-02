---
id: "BUG-076"
title: "Context-overflow 400 is not recognized, so the session never compacts and wedges permanently"
priority: "P1"
type: "bug"
area: "BUG"
spec: "invariants/coding-session-behavior.md"
status: "qa"
created: "2026-12-01"
updated: "2026-12-01"
---

# Context-overflow 400 is not recognized, so the session never compacts and wedges permanently

## Intake

- Source: owner report ("ort is stuck" on ms1 / `matrillosub1`)
- Severity: P1 — the session is unusable and every follow-up prompt fails; work in the
  session is at risk and the only recovery is to abandon it.
- Product: `opencode-modded-rust` (ORT)
- Reported: 2026-11-30, investigated 2026-12-01

## Summary

A long session on a **custom Novita model** (`novita-ai`,
`deepseek/deepseek-v4.1-flash-1017`) grew past the model's real context window. ORT neither
compacts proactively nor recognizes the provider's overflow error, so **every** subsequent prompt
(including the user's `continue`) returns `400 "The input is longer than the model's context
length"` and the session is permanently wedged. There is no recovery path short of starting a new
session and losing the transcript.

## Reproduction / evidence (live)

- Session: `ses_3ee284159f5949fba1791a0ed9431bc4`, workspace `/home/matrillo/apps/aa-studies`,
  model `novita-ai/deepseek/deepseek-v4.1-flash-1017`, opened 2026-11-30T02:42:09, up ~24h.
- First failure 2026-11-30T02:47:26, user `continue` re-failed 2026-11-30T23:02:34 with the same
  error. Every turn since is blocked.
- `~/.local/share/opencode/traces/server.log` (ms1):
  ```
  ERROR opencode_session::prompt: Provider error for session ses_3ee28415...:
    API error: 400 Bad Request: {"message":"The input is longer than the model's context length
    trace_id: 3883022ebbea928dc3358fb1f2da902b","type":"invalid_request_error"}
  ERROR opencode_session::prompt: Prompt loop error ... API error: 400 Bad Request ...
  ERROR opencode_server::routes: session prompt failed session_id=ses_3ee28415...
    provider_id=novita-ai model_id=deepseek/deepseek-v4.1-flash-1017 error=API error: 400 ...
  ```
  Note ORT classified it as a generic **`API error: 400`**, not a context-overflow error.
- Last successful prompts before the wall were ~76k-80k prompt tokens; the model's real limit is
  lower than the 128k ORT assumed.

## Root cause

Three gaps combine:

1. **Wrong fallback context limit.** `get_model_context_limit()` (`crates/opencode-provider/src/models.rs:343`)
   has no branch for `deepseek-v4.1-flash`/`-1017` and returns the hardcoded `128000`. A custom
   models.dev-missing model therefore gets a 128k window, so `should_compact` believes there is
   room and never compacts before the provider's real (smaller) limit.
2. **Overflow text not recognized.** `ProviderError::is_overflow()` (`crates/opencode-provider/src/provider.rs:130-146`)
   has no pattern matching `"input is longer than the model's context length"` (the list has
   `greater than the context length` and `input is too long for requested model`, neither of which
   matches). So the 400 is surfaced as a generic `ApiError`, never as `ContextOverflowError`
   (`crates/opencode-session/src/message_v2.rs:671`).
3. **No reactive overflow compaction.** The prompt loop only compacts proactively from the (wrong)
   token-vs-limit check at `crates/opencode-session/src/prompt.rs:1352`. There is no path that, on a
   provider overflow error, compacts and retries, so a single missed prediction wedges the session
   forever.

## Suggested fix

- Add overflow patterns for the Novita/DeepSeek phrasing, e.g. `(?i)input is longer than .*context
  length` / `(?i)longer than the model'?s context length`, to `OVERFLOW_PATTERNS`.
- Add a **reactive** overflow path in the prompt loop: on a recognized `ContextOverflowError`,
  run `trigger_compaction` and retry the step once (bounded), instead of terminating the turn.
- Treat unknown/custom model context windows as unknown rather than assuming 128k, or derive the
  limit from the provider; over-estimating defeats proactive compaction.

This violates `invariants/coding-session-behavior.md` line 15 (every run must reach a terminal
state and be resumable; provider error included) and line 18 (provider step bounded/finalized).

## Disposition

Open — fix implemented and verified locally; pending QA on a rebuilt binary.

## Dev Notes

- Live confirmation: tmux pane on ms1 (`68:0.0`) header is exactly
  `# New session - 2026-11-30T02:42:09.413935759+00:00` at `80,015` tokens, with two stacked
  `400 ... The input is longer than the model's context length` errors after `Build`. TUI is
  responsive at the prompt but every send 400s.
- `POST /session/{id}/compaction` (`start_compaction`, routes.rs:917) only calls
  `session.start_compacting()` (a status flag); it does **not** prune/summarize, so it cannot rescue
  this state without the code fix.
- Investigation only; no code change yet. Live session left untouched pending owner decision on
  rescue (new session vs. switch to a larger-context model).

### 2026-12-01 — permanent fix implemented (owner-directed)

Owner direction: models must declare token limits sourced from the provider itself; a model without a
declared limit must not run (enforce the convention).

**Changes (working tree, not yet committed):**

1. **Overflow recognition** — `crates/opencode-provider/src/provider.rs`: added `OVERFLOW_PATTERNS`
   entries for the Novita/DeepSeek phrasing `input is longer than … context length` (plus
   `longer than the model's context length` and `maximum input length`). Unit test
   `test_overflow_detection_novita_deepseek_context_length`.
2. **Limit enforcement (root cause)** — no more name-based guessing:
   - `crates/opencode-provider/src/bootstrap.rs`: a config model with no limit and no catalog base
     now gets `context = 0`, `output = 0` (the "unspecified" sentinel) instead of `128000`/`4096`.
     Tests: `config_model_without_limits_does_not_guess_a_context_window`,
     `config_model_with_explicit_limits_uses_them`, `config_model_inherits_catalog_limits_from_existing`.
   - `crates/opencode-provider/src/models.rs` + `lib.rs`: removed the name-guessing
     `get_model_context_limit()` and unused `default_model_limits()`.
   - `crates/opencode-session/src/llm.rs`: no name-based fallback (unknown → 0).
   - `crates/opencode-session/src/prompt.rs`: new `resolve_model_limits()` resolves limits from the
     provider catalog and **refuses to run** a model whose `context_window == 0` (or one not in the
     catalog) with an actionable error pointing at `provider.<id>.models.<model>.limit.{context,output}`.
     It is resolved once before the prompt loop; `should_compact()` now consumes those resolved limits.
     Tests: `resolve_model_limits_uses_provider_catalog`,
     `resolve_model_limits_refuses_unknown_context_window`,
     `resolve_model_limits_refuses_model_not_in_catalog`.
3. **Config-declared limits (enables the convention for custom models)** — the config schema had no
   way to declare a limit, so a custom model outside the catalog could never satisfy the new rule:
   - `crates/opencode-config/src/schema.rs`: added `ModelLimitConfig { context, output }` and
     `ModelConfig.limit`, with `DeepMerge` support (partial overrides merge).
   - Both config→bootstrap conversions forward it: `crates/opencode-cli/src/main.rs` and
     `crates/opencode-server/src/server.rs` `model_to_bootstrap()` (these were silently dropping
     limits before).
4. **Last-line enforcement for every caller** — `crates/opencode-provider/src/bootstrap.rs`
   `AliasedProvider::ensure_model_has_limits()` rejects `chat`/`chat_stream` when the selected model's
   `context_window`/`max_output_tokens` is `0`. This covers the TUI prompt loop, `run`, and the
   standalone `opencode-agent` executor (which bypasses `loop_inner`).
5. **Reactive overflow safety net** — `crates/opencode-session/src/prompt.rs`: if the provider still
   returns an overflow (typed or via `is_overflow` on the message), the loop compacts the history
   once and retries the same step (bounded to one retry per turn). `compact_history()` inserts the
   compaction marker **before** the newest user prompt so the pending prompt survives the filter; if
   nothing older exists it returns a clear terminal error instead of wedging.
   Tests: `reactive_compact_preserves_pending_user_prompt`,
   `reactive_compact_returns_none_without_older_history`.

**Verification (local dev host `matrillobase1`, working tree):**

- `cargo fmt --all --check` — clean.
- `SCOPEMUX_SKIP_NATIVE_BUILD=1 cargo clippy --workspace --all-targets` — no hard errors (pre-existing
  warnings only, in `opencode-cli` tests).
- `SCOPEMUX_SKIP_NATIVE_BUILD=1 cargo test --workspace --exclude opencode-cli -- --test-threads=1`
  — exit 0, all suites pass (incl. `opencode-session`, `opencode-provider`, `opencode-server`).
- `ort-build` — binary builds with the prebuilt native bundle.

**Live binary QA (`target/debug/opencode-modded-rust run`, temp config):**

- `deepseek/mystery` with **no** declared limits → refused before any network call:
  `Invalid request: Model 'mystery' is missing a provider-declared context limit (limit.context);
  ORT refuses to run models with unknown context windows. Set provider.<id>.models.mystery.limit.context…`.
- `deepseek/declared` with `limit: { context: 65536, output: 4096 }` → passes the guard and reaches the
  provider (expected fake-model 400), proving declared limits make a custom model runnable.
- Default `opencode-go/deepseek-v4.1-flash` catalog limit is `context: 1000000, output: 384000`
  (`~/.cache/opencode/models.json`), so the default model is unaffected.
- Collateral: `run_child_task` background-subagent `select!` is now `biased` so an already-cancelled
  child cannot inject a result into the parent (the new fast model-limit error exposed a scheduling
  race); test `cancelled_background_run_injects_nothing_into_the_parent` now passes consistently.

**Live incident rescue (Option A, executed):** the wedged session `ses_3ee28415…` on `matrillosub1`
was not modified. A fresh ORT session was started in `~/apps/aa-studies` on the default
`opencode-go/deepseek-v4.1-flash` (provider-declared 1M window) with a handoff prompt. It verified,
committed (`b2ecb75c`), merged remote `development` (merge `710501a8`) and pushed the completed VEGA
Terminal XSRC-020 work; `XSRC-020` stays in `qa`. No chat context was recoverable, but all on-disk
work was preserved. (aa-studies repo, not this repo.)

**Still required for close:**

- Owner QA/decision on the built change (code is in the working tree, **not committed**).
- Optional end-to-end proof of reactive compaction: point a session at a provider whose real window is
  smaller than its declared `limit.context`, let it overflow, and confirm it compacts + retries once
  instead of wedging. (Unit/integration paths are covered; this needs a live provider quirk.)
- Orphan cleanup on `matrillosub1`: the four old `opencode-modded-rust serve` processes
  (ports 3187/3188/3189/3193) plus their two leftover `plugin-host.ts` children were stopped
  (owner-approved). No ORT listeners remain on those ports.
