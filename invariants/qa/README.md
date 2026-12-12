# QA Invariants

Durable verification rules for this repo. Keep this list small and
evidence-backed.

## Focused Test Commands

- Rust behavior changes run the narrowest crate tests first, for example:
  `cargo test -p opencode-agent`.
- Compile/API changes run `SCOPEMUX_SKIP_NATIVE_BUILD=1 cargo check -p opencode-cli`.
  The skip is valid for checking; it does not produce a linkable binary.

## Native ScopeMux Build Requirement

- Building `opencode-modded-rust` needs the native ScopeMux provider. Either:
  - use the cached prebuilt bundle:
    `SCOPEMUX_PREBUILT_DIR="$(scripts/ensure-native-artifacts.sh --check | tail -n 1)"`,
    or
  - provide a `scopemux-core` source tree and let `build.rs` compile it.
- `SCOPEMUX_SKIP_NATIVE_BUILD=1 cargo build` fails at link time with undefined
  `project_context_*` symbols. Do not report that as a product failure.
- `third_party/scopemux-core` is absent in the normal dev checkout; a plain
  `cargo build` fails its build script. Use the prebuilt bundle or
  `scripts/fetch-scopemux-core.sh`.

## Runtime Smoke For Permission Changes

- Verify both paths when a change touches permissions:
  - plain CLI: `opencode-modded-rust run --agent <agent> "<probe>"`
  - server/TUI: `serve` + `POST /session/{id}/prompt`, or the TUI.
- A permission fix must show the denied operation did **not** happen (no file
  created, no command output) and that an allowed operation still works.

## Board Completion

- Record the commands, results, and runtime evidence on the board card.
- A card may move to `done` only with recorded QA evidence or explicit owner
  direction.

## 90-Day Shipped-Unverified Auto-Close (owner policy, 2026-12-06)

- A card whose change is **merged, shipped in a `main` release, and fleet-deployed**
  may remain in `qa` while its only remaining gate is a live/subjective check
  (e.g. streaming "feel", or a check that only surfaces through real use).
- If no defect or regression is reported within **90 days of the ship date**, move
  the card to `done` with disposition `Fixed` and a closeout note recording the
  shipped `v<version>`, the deploy/merge commit, and the 90-day date.
- The 90-day clock starts at the **release ship date** (the `v<version>` release
  merge/deploy), not the card creation date.
- This is the owner's explicit direction for this class of card; it refines, and
  does not override, the general "recorded QA or explicit owner direction" rule.
- **Prefer deterministic verification first.** If a harness check can verify the
  behavior (`scripts/qa/`), run it and close on the evidence instead of waiting the
  90 days. The clock is a backstop for subjective/live-feel gates only.
- Any defect report inside the window supersedes the auto-close: fix and record it
  on the same card before closing.


## Session Resource Containment (BUG-102 / BUG-103)

- Plugin-host lifecycle: start `serve` in a scratch dir and confirm `plugin-host.ts`
  children exist; `SIGTERM` the server and assert exit 0 with no surviving children.
  `SIGKILL` the server and assert the next `debug servers --clean` reaps any PPID-1
  `plugin-host.ts` orphan (it matches only `<cache>/opencode/plugin-host.ts`).
- Session memory bound: run with `OPENCODE_SESSION_MEMORY_MAX_MB=<N>`. On Linux the
  server must run under a transient `ort-session-<port>.scope` with `MemoryMax=<N>M`
  and `MemorySwapMax=0`; co-located services must survive and the TUI must print the
  `ort --session <id>` resume hint when the bound trips. Unset must behave as before
  (no scope, no `RLIMIT_AS`).
