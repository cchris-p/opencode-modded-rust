---
id: "FUTURE-PROOFING-019"
title: "Activate the Qwen tool-reliability shim set with shim-registry records"
priority: "P2"
type: "feature"
area: "FUTURE-PROOFING"
spec: "wiki/harness-substrate.md"
status: "done"
created: "2026-12-11"
---

# Activate the Qwen tool-reliability shim set with shim-registry records

## Summary

Define and activate the **Qwen tool-reliability shim set** — the deterministic
additions that compensate for weak local Qwen tool-calling — and register them
using the canonical substrate vocabulary: **shims** (`wiki/harness-substrate.md:104`)
activated for a model class, tracked in the **shim registry**
(`wiki/harness-substrate.md:288`).

This is the "DeepSeek-ported capabilities" pattern extended to Qwen: DeepSeek
got the `BUG-006`/`BUG-060`/`BUG-062` native tool-call normalizers; Qwen gets
schema normalization, tool-call repair, and the repetition guard, activated when
the model class is `qwen*`.

Activation in this card is the **model-class predicate** `qwen*` (resolved
provider/model id). Migration to capability-profile **data**
(`FUTURE-PROOFING-003`/`-015`) is explicitly out of scope here: the user wants
the functionality now, with config/profile storage as a separate effort.

## Scope

- **Shim entries** (implementation lands in the linked cards; this card owns
  activation + registry):
  - `skill-schema-flatten` — tool-schema normalization (from `BUG-095`).
  - `tool-call-repair` — empty/`{}` skill name → list-and-return actionable
    response + example call (from `BUG-095`).
  - `repetition-guard` — cross-step identical-call breaker (from `BUG-096`).
- **Activation predicate.** Add a small model-class detection helper that
  matches `qwen*` on the resolved provider/model id; document its location.
  - `repetition-guard` is **universal** (all models) — a runaway loop is unsafe
    for any model and the guard has no model-specific downside.
  - `skill-schema-flatten` and `tool-call-repair` are **gated on the Qwen
    class**.
- **Shim-registry records.** For each shim record: name, owner, trigger
  condition, firing counter, cost per firing, kill switch, retirement criterion,
  board link, related board item (`wiki/harness-substrate.md:288`).
- **Instrumentation.** Wire firing counters and a per-shim kill switch to
  config/env, and log firings so a zero-firing shim is visible.
- **Future migration note.** Record that these move to the capability-profile
  store when `FUTURE-PROOFING-003` lands; update `invariants/providers.md` and
  `invariants/future-proofing.md` where the activation rule is stated.

## Acceptance Criteria

- The three shims are registered with every required registry field and board
  link.
- A Qwen-class session activates the gated shims; a non-Qwen model does not
  activate the gated shims (the repetition guard remains universal).
- Each shim's kill switch disables it at runtime; firing counters increment and
  are readable.
- Tests cover the activation predicate, the kill switch, and the firing counter.
- Invariants/docs updated; the only model-id policy is the temporary `qwen*`
  predicate, explicitly flagged for profile migration.

## Non-Goals

- Building the full capability-profile store (`FUTURE-PROOFING-003`) or
  migrating ScopeMux activation (`FUTURE-PROOFING-015`).
- Retiring shims or establishing the absorption-review/retirement cadence.
- Any model-id policy for non-Qwen classes.
- Changing the default model.

## Dependencies

- Depends on `BUG-095` and `BUG-096` (it activates and registers their shims).
- Related: `FUTURE-PROOFING-003` (profiles + shim registry),
  `FUTURE-PROOFING-015` (profile-driven activation precedent),
  `BUG-006`/`-060`/`-062` (the earlier normalizer shims).

## Verification

- Unit tests: `qwen*` predicate matches; non-qwen does not gate; kill switch off
  disables; firing counter increments.
- Manual/fixture: a Qwen-class session logs the shim firing; a non-Qwen session
  does not gate.
- `cargo test` for the touched crates; `cargo fmt --all -- --check` clean.
### PR

- PR #256 merged into `development`; awaiting QA on the merged build.

### QA evidence

- Development HEAD: `f547c00` (after PR merge); binary `target/debug/opencode-modded-rust`.
- `QA_BIN="$PWD/target/debug/opencode-modded-rust" scripts/qa/ort-qa.sh all` — `ort-qa: ALL CHECKS PASSED`.
- `cargo fmt --all -- --check` — clean.
- `SCOPEMUX_SKIP_NATIVE_BUILD=1 cargo clippy --workspace --all-targets` — clean (warnings only, no errors).
- `SCOPEMUX_SKIP_NATIVE_BUILD=1 cargo test --workspace --exclude opencode-cli -- --test-threads=1` — all suites passed (0 failures).
- Re-verified by agent 2026-12-13 at HEAD `58c2734`: rebuilt binary (`cargo build -p opencode-cli` with prebuilt native) + `QA_BIN=target/debug/opencode-modded-rust scripts/qa/ort-qa.sh all` — `ort-qa: ALL CHECKS PASSED`.
