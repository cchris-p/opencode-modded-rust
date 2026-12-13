---
id: "BUG-109"
title: "DeepSeek supported variant names are not declared canonically"
priority: "P1"
type: "bug"
area: "BUG"
spec: "invariants/providers.md"
status: "done"
created: "2026-12-13"
updated: "2026-12-13"
---

# DeepSeek supported variant names are not declared canonically

## Intake

- Source: owner report 2026-12-13 against the newest released build
  (`v0.1.18`): "deepseek still doesn't canonically say its supported variant
  names."
- Severity: P1 — the documented invariant says the DeepSeek catalog is the
  single source of truth for model metadata, but the supported variant names
  are not in that catalog at all. They are re-derived by three independent
  hardcodes, so the invariant is false and the copies can drift.

## Symptom

`DeepSeekModelSpec` / `bundled_models_dev()` — the canonical DeepSeek catalog —
declares no variants. The `low`/`high`/`max` names only exist as literal arrays
inside request validation, the runtime variant transform, and the server
catalog fallback. Nothing in the canonical spec says which effort names DeepSeek
supports.

## Evidence

- `crates/opencode-provider/src/deepseek.rs:46` — `DeepSeekModelSpec` had no
  `variants` field.
- `crates/opencode-provider/src/deepseek.rs:150` — `bundled_models_dev()` emitted
  `variants: None` (still `None` on `v0.1.18`).
- `crates/opencode-provider/src/deepseek.rs:179` — `apply_reasoning_effort`
  hardcodes the `low/high/max` allowlist.
- `crates/opencode-provider/src/transform.rs:800-802` — `transform::variants`
  hardcodes `["low", "high", "max"]` again, gated on the provider npm.
- `crates/opencode-provider/src/openai.rs:1170-1178` — `openai_reasoning_effort`
  hardcodes the same pass-through a fourth time.
- `crates/opencode-server/src/routes.rs:6098,6112` — `synthetic_variant_names`
  hardcodes the same set a third time for the catalog API.
- `invariants/providers.md:14-15` — claims DeepSeek metadata comes from the
  canonical spec and that effort is capability-driven. The variant names are
  neither declared nor capability-driven.

## Why the QA fix looked like it failed

`FEAT-093` (QA) is the card that governs `ctrl+k` variant cycling. Its QA
finding was a *wrong set* (`low/medium/high`) and *effort not sent* on
`opencode-go`; that was fixed by PR #250 (`69b0cd3`, in `v0.1.16`+). PR #250
changed `bootstrap.rs`, `openai.rs`, and `routes.rs`, but **not**
`deepseek.rs` or `transform.rs`. `FEAT-093` also explicitly listed "Changing
which variants a provider/model advertises, or the variant payload transform
(`opencode-provider/src/transform.rs`)" as a **non-goal**. Canonical
declaration was never carded, never implemented, and never tested — so the
names still do not live in the canonical spec on the newest release.

## Root cause

The DeepSeek variant names were added as behavior first: each layer spelled out
`low/high/max` where it needed them. The canonical catalog was never extended
with a `variants` field, so there is no single source of truth and no test that
would fail if the copies diverged.

## Required outcome

1. `DeepSeekModelSpec` declares its supported reasoning-effort variants (or
   references one canonical `DEEPSEEK_REASONING_EFFORTS` constant) as part of
   the canonical catalog.
2. `bundled_models_dev()` emits those variants (models.dev-shaped
   `reasoningEffort` entries), so the fallback catalog itself says what
   DeepSeek supports.
3. `apply_reasoning_effort`, `transform::variants`, and the server
   `synthetic_variant_names` all consume that one definition instead of
   repeating literals.
4. A test fails if a new consumer hardcodes a divergent set.

## Acceptance

- [ ] The canonical DeepSeek spec declares `low`/`high`/`max`.
- [ ] `bundled_models_dev()` returns `variants` for both DeepSeek models.
- [ ] Request validation, `transform::variants`, and the server catalog derive
      names from the canonical constant (no remaining literal arrays).
- [ ] Existing behavior is preserved: `deepseek` and `opencode`/`opencode-go`
      DeepSeek models advertise `low/high/max`; other providers keep their own
      policy; `medium` is still rejected/suppressed.
- [ ] `cargo test -p opencode-provider` and `cargo test -p opencode-server`
      pass.

## Verification

- `cargo test -p opencode-provider` (new catalog-declares-variants test)
- `cargo test -p opencode-server` (catalog names match the canonical const)
- `cargo fmt --all --check`, `cargo clippy -p opencode-provider -p opencode-server`

## Related

- `FEAT-093` (`boards/qa/Cycle model variants with ctrl+k and show the active
  mode in the prompt box.md`) — QA card whose non-goal excluded this work.
- PR #250 / `69b0cd3` — fixed the wrong set and effort delivery, not
  canonicalization.
- `BUG-104` — OpenAI catalog accuracy; same "catalog must be authoritative"
  principle.
- `invariants/providers.md:14-15`.

## Not in scope

- Changing which efforts DeepSeek supports.
- The `opencode-go` gateway policy (already fixed by PR #250).

## Implementation (2026-12-13, uncommitted on `development`)

- `crates/opencode-provider/src/deepseek.rs` — added canonical
  `DEEPSEEK_REASONING_EFFORTS = ["low", "high", "max"]`, an
  `effort_variants()` / `effort_variants_for()` models.dev-shaped builder, a
  `variants` field on `DeepSeekModelSpec`, and `bundled_models_dev()` now emits
  `Some(variants)`. `apply_reasoning_effort` validates against the constant.
- `crates/opencode-provider/src/transform.rs` — `variants()` returns
  `deepseek::effort_variants()` instead of a literal array.
- `crates/opencode-provider/src/openai.rs` — `openai_reasoning_effort` DeepSeek
  pass-through looks names up in `DEEPSEEK_REASONING_EFFORTS` (`xhigh` remains
  the `max` alias).
- `crates/opencode-server/src/routes.rs` — `synthetic_variant_names` derives
  from `DEEPSEEK_REASONING_EFFORTS`.
- Tests: `deepseek::tests::canonical_catalog_declares_supported_variants` and
  `routes::variant_listing_tests::deepseek_variant_names_match_the_canonical_catalog`.
- Verification: `cargo test -p opencode-provider --lib` (169 passed),
  `cargo test -p opencode-server --lib` (96 passed), `cargo fmt --all`.
- Not yet: commit, branch/PR into `development`, release. Workspace clippy on
  this toolchain has pre-existing `-D warnings` failures in untouched crates
  (`opencode-types`, `opencode-core`, etc.).

## Merge

- PR: https://github.com/cchris-p/opencode-modded-rust/pull/271
- Merged into `development` as `6dc4016` (2026-12-13); CI `fmt`, `check`,
  `clippy`, `test`, and `native` all passed.
- Remaining gate: ORT self-QA on the merged `development` build — confirm the
  catalog exposes `low`/`high`/`max` for `deepseek` and `opencode-go` DeepSeek
  models from the canonical spec, and that other providers are unchanged.

## QA — 2026-12-13 (merged `development`)

Integrated server-path QA on the merged build (no unit-test-only pass):

- Artifact: `target/debug/opencode-modded-rust` built from `development` at
  `5ff3a39` with `SCOPEMUX_CORE_DIR=/Users/cchrisleepyles/apps/scopemux-core`.
- Harness: isolated `HOME`/XDG via `scripts/qa/ort-qa-lib.sh`, seeded
  models.dev cache, config-declared `deepseek` and `opencode-go` providers,
  real `GET /config/providers`.
- Command: `/tmp/ort-qa-catalog-variants.sh`
- Observed:
  - providers: `deepseek, ollama, opencode-go`
  - `deepseek/deepseek-flash`: `['high', 'low', 'max']`
  - `deepseek/deepseek-v4-pro`: `['high', 'low', 'max']`
  - `opencode-go/deepseek-v4.1-flash`: `['high', 'low', 'max']`
  - result: `catalog-variants: PASSED`
- Teardown: isolated server killed by the harness cleanup trap; no orphaned
  `opencode-modded-rust serve` or mock process from this run.
- Result: PASS. The catalog now derives DeepSeek's variant names from the
  canonical spec on the real provider path.
