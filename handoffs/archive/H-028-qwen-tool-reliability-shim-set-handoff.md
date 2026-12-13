---
id: "H-028"
title: "Qwen tool-reliability shim set (skill schema/repair + repetition guard) - Handoff"
status: "done"
created: "2026-12-11"
updated: "2026-12-13"
owner: ""
target: ""
blocked_reason: ""
needs_human: ""
items: ["BUG-095", "BUG-096", "FUTURE-PROOFING-019"]
---

# Qwen tool-reliability shim set - Handoff

## Objective

Stop the Qwen-via-Ollama tool-call failure class that produced **161 identical
`skill {}` calls and 5.6M input tokens in one turn**, and make the fix durable as
a registered **shim set** activated for the Qwen model class.

Three board items, executed in dependency order:

| Order | Item | Role |
|---|---|---|
| 1 | `BUG-095` | Tool-schema + tool-call-repair shims: flatten the `skill` union schema, stop silent `{}` coercion, make the empty/missing-name response actionable. |
| 2 | `BUG-096` | Repetition-guard shim + bounded default backstop: cross-step identical-call breaker and a non-zero `build` ceiling. |
| 3 | `FUTURE-PROOFING-019` | Activation + shim-registry: gate the gated shims on `qwen*`, keep the guard universal, register all three with firing counters/kill switches. |

CANONICAL VOCABULARY: use **shim** for each added behavior and **shim set** for
the group; use **capability profile** only for the future data-driven activation
(not built here). Do not call the set a "harness" — in this repo "harness" is the
product-wide substrate (`wiki/harness-substrate.md`).

## Next agent: start here

1. Read this handoff and the three cards in full
   (`boards/todo/` BUG-095, BUG-096, FUTURE-PROOFING-019).
2. Confirm `git branch --show-current` is `development` and the worktree is clean.
3. Execute item 1 first via the repo PR workflow (`board-item-to-pr` on
   `BUG-095`): branch from `development`, implement, pass Gate 1, open PR, merge.
4. Repeat for `BUG-096` (Gate 2), then `FUTURE-PROOFING-019` (Gate 3),
   each from the freshly merged `development`.
5. Move each card to `qa` (not `done`) with recorded evidence after its PR
   merges; run the repo QA (`ort-self-qa`) before final completion.

Do not start Phase 2/3 before the prior gate passes. Do not edit code and cards
in one PR unless the card says so; keep one PR per item.

## Why this ordering (inferred from item contents)

- `BUG-095` and `BUG-096` are the actual behavior fixes. `FUTURE-PROOFING-019`
  only *activates and registers* them, so it cannot land first.
- `BUG-095` and `BUG-096` are **file-disjoint** (`crates/opencode-tool/**`,
  `crates/opencode-provider/src/stream.rs` vs
  `crates/opencode-session/src/prompt.rs`, `crates/opencode-agent/**`) and can be
  developed in parallel. For a single implementation agent, land them
  sequentially as two small PRs to keep review and rollback clean.
- `FUTURE-PROOFING-019` depends on both; it is the integration/registration gate.

## Phase 1 — `BUG-095`: skill schema + repair (`development`)

Implement, then verify before moving on:

- Flatten `SkillTool::parameters()` (`crates/opencode-tool/src/skill.rs:332-358`):
  plain `type: object`, `required: ["name"]`, `name` string + `skill_name` alias
  + `arguments` object + `prompt` string; **no** top-level `anyOf`/`oneOf`/`allOf`.
- Keep `SkillInput`/`resolve_skill_name` accepting either `name` or `skill_name`
  (`skill.rs:21-32`, `:180-196`).
- Replace silent empty-object coercion on the tool path
  (`crates/opencode-provider/src/stream.rs:788`, `:929-930`) with a detectable
  error/warn; never silently discard raw arguments.
- Empty/missing-name response: after discovery, return available skill names +
  literal example `{"name":"<skill>"}`; a bare `{}` call = list-and-return.
- Add a schema test/lint: no tool may emit a top-level union schema.

**Gate 1 (must pass):** `cargo test -p opencode-tool` + provider fixture tests
green; schema-shape test asserts no top-level union; empty-name response lists
names + example. A fixture replay that previously yielded `input: {}` for `skill`
now carries arguments and executes.

## Phase 2 — `BUG-096`: repetition guard + backstop (`development`)

- Add the cross-step guard in `crates/opencode-session/src/prompt.rs` (step
  `:1336`, `step += 1` `:1530`, tool batch `:2398`): rolling window of
  `(tool_name, canonical_json(input))`, trip at **3 identical**, finalize via
  `finalize_incomplete_turn` with a visible message.
- Set `build` `max_steps` to **200** (`crates/opencode-agent/src/agent.rs:207`)
  as defense-in-depth; document it under "Runtime bounds" in `README.md` and
  `AGENTS.md` as an intentional parity deviation.
- Reconcile the dead `StreamProcessor` doom-loop
  (`crates/opencode-session/src/llm.rs:262`, threshold `:22`): wire it in or
  remove/relabel it — no duplicate, unwired "guard".
- Emit a structured `tracing::warn!` + counter on trip for Phase 3.

**Gate 2 (must pass):** fixture test trips at 3 identical `(tool,{})` calls with
a visible terminal message; three distinct `write`s still proceed; `build`
`max_steps == 200`; firing logged.

> Phase 1 and Phase 2 are parallel-safe by file ownership. If one agent runs
> both, do Phase 1 first (it is the root-cause fix), then Phase 2.

## Phase 3 — `FUTURE-PROOFING-019`: activation + registry (`development`)

Only after Gates 1 and 2 pass:

- Register shims `skill-schema-flatten`, `tool-call-repair`, `repetition-guard`
  with name, owner, trigger, firing counter, cost/firing, kill switch,
  retirement criterion, board link (`wiki/harness-substrate.md:288`).
- Add the `qwen*` model-class predicate; gate `skill-schema-flatten` and
  `tool-call-repair` on it; keep `repetition-guard` **universal**.
- Wire per-shim kill switch + firing counter to env/config; log firings.
- Record the future migration to capability-profile data
  (`FUTURE-PROOFING-003`/`-015`) and update `invariants/providers.md`,
  `invariants/future-proofing.md`.

**Gate 3 (must pass):** qwen-class activates gated shims, non-qwen does not;
kill switch disables each shim; counters increment; tests for predicate, kill
switch, counter; docs updated.

## Preserved requirements (from the cards)

- Back-compat: both `name` and `skill_name` keep working.
- The guard must not block legitimate repeated calls with different inputs.
- No general step-cap regression for normal sessions (200 is a pathological
  ceiling, not a normal bound).
- No full capability-profile store or ScopeMux migration in this handoff.
- Everything lands on `development`; one PR per item via the repo PR workflow.

## Explicit non-goals

- Reworking provider architecture or consolidating prompt loops.
- Changing the default model or ScopeMux activation.
- Building profile-selection UI or automating profile selection.

## Executable sequence

1. Branch from `development`; implement `BUG-095`; Gate 1; PR; merge.
2. From updated `development`; implement `BUG-096`; Gate 2; PR; merge.
3. From updated `development`; implement `FUTURE-PROOFING-019`; Gate 3; PR;
   merge.
4. After all three merge: move the three cards to `qa` (not `done`) pending the
   agent QA pass, and record evidence on each card.

Use `board-item-to-pr` per item for the branch/PR/merge mechanics. This handoff
is planning-only; it does not execute the work.


## Execution status (2026-12-11)

- Phase 1 `BUG-095` -> PR #251 merged.
- Phase 2 `BUG-096` -> PR #252 merged.
- Phase 3 `FUTURE-PROOFING-019` -> PR #256 merged.
- All three cards are in `qa` with PR + self-QA evidence (`scripts/qa/ort-qa.sh all` passed).

## Next Agent Instructions

**Current state:** Phases 1-3 are merged on `development` at `c16ca67`; `BUG-095`, `BUG-096`, and `FUTURE-PROOFING-019` are in `qa` with PR and self-QA evidence. Code, docs, and invariants are pushed.

**Start here:** read the three cards in `boards/qa/` and `crates/opencode-tool/src/shims.rs`.

**Verify:**
- `cargo test -p opencode-tool`
- `cargo test -p opencode-session`
- `cargo test -p opencode-agent`
- `cargo fmt --all -- --check`
- `SCOPEMUX_SKIP_NATIVE_BUILD=1 cargo clippy --workspace --all-targets`
- `QA_BIN="$PWD/target/debug/opencode-modded-rust" scripts/qa/ort-qa.sh all`

**Known issues:** `skill-schema-flatten` is a registered no-op after BUG-095 flattened the source schema; it remains as a guard for any future top-level union on the Qwen class. The QA binary needs a native bundle, e.g. `SCOPEMUX_PREBUILT_DIR=~/.cache/opencode-modded-rust/native/<hash>` because `third_party/scopemux-core` is absent in this checkout.

**Gates:** owner QA/playtest on the merged `development` build before promoting any of the three cards to `done`.

**Do not:** touch `main`; commit unrelated worktree changes (a concurrent session is editing `crates/opencode-provider/src/bootstrap.rs` and `crates/opencode-server/src/routes.rs`); discard or stash those files.

**References:** `handoffs/H-028-qwen-tool-reliability-shim-set-handoff.md`; PRs #251, #252, #256; `invariants/providers.md`; `invariants/future-proofing.md`; `wiki/harness-substrate.md`.
