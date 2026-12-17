---
id: "H-032"
title: "BUG-116 + BUG-112: ScopeMux map-build stall and log flood - Handoff"
status: "complete"
created: "2026-12-15"
updated: "2026-12-16"
owner: ""
target: "development"
blocked_reason: ""
needs_human: ""
items: ["BUG-116", "BUG-112"]
---

# BUG-116 + BUG-112: ScopeMux map-build stall and log flood - Handoff

> **ID correction (2026-12-16):** the ScopeMux map-build card is now
> `BUG-116` (originally filed/merged as `BUG-111`); `BUG-111` is the earlier
> child-task permission card. PR/commit history may retain the old id.

## Objective

A ScopeMux-enabled ORT session stalls with no assistant output when a file-seed
prompt is sent on a workspace that contains a large vendored tree. Two coupled
defects cause it:

- **BUG-116 (P1):** the initial workspace map build runs synchronously inside the
  async prompt retrieval path, with no timeout and no degrade-to-generic, so the
  turn blocks indefinitely. Map discovery also indexes `vendor/` trees.
- **BUG-112 (P2):** the shipped native `scopemux-core` artifact emits unbounded
  INFO/DEBUG logging (including hundreds of thousands of `Attempt to free
  untracked memory` warnings), writing multiple GB of stderr during the same
  build and slowing it further.

Non-negotiable: **implement the real fix, not a workaround.** Do not paper over
it by narrowing the user's workspace, disabling ScopeMux, or telling the user to
move the file. The turn must always complete (ScopeMux when ready, otherwise
generic fallback with a recorded reason), and the native artifact must stop
flooding stderr.

## Included Board Items

- `BUG-116` ScopeMux initial map build blocks the prompt turn with no timeout or
  generic fallback (session appears stalled)
- `BUG-112` scopemux-core native artifact emits unbounded debug logging during
  map build

## Why This Composition

One incident, two independently fixable surfaces:

- `BUG-112` is the native core build/packaging + Rust adapter logging surface
  (`scripts/package-native-artifacts.sh`, `crates/opencode-scopemux/build.rs`,
  the pinned `third_party/scopemux-core`, adapter log routing).
- `BUG-116` is the Rust runtime surface (`opencode-scopemux` supervisor/provider,
  `opencode-session` retrieval fallback, `opencode-types` discovery exclusions).

They are separable, independently reviewable PRs. They compose in one handoff
because they are the same failure and `BUG-116`'s latency/QA measurement is much
cleaner once `BUG-112`'s log flood is gone. Both block a clean `SCOPE-020` pass
("no wedges").

## Confirmed Evidence (do not re-derive)

- Shipped artifact v0.1.19 has native ScopeMux compiled in
  (`strings` shows `workspace map unavailable`, `scopemux_queries_missing`,
  `scopemux-map:`).
- Small workspace (`c-alpha-bank`, 7 C files): retrieval completes, logs
  `retrieval provider selected provider=scopemux profile="deepseek-experiment" representation=Search candidates=20 budget=400`,
  and injects the bounded `<system-reminder>ScopeMux search context ...`; the
  model replies.
- Full workspace (`/home/matrillo/apps/c-cpp-projects`, multi-project sandbox):
  1,112 discovered code files, **1,038 under `terminal-chat-llm/vendor`**
  (vendored curl/json-c). Map worker stuck parsing vendor after 5.5+ min, RSS
  > 1 GB, `retrieval provider selected` never emitted, session status `busy`
  with zero assistant output.
- Same repro: 371,509+ `Attempt to free untracked memory`
  (`third_party/scopemux-core/core/src/parser/ts_query_processor.c:469` /
  `:1045`) plus `[QUERY_DEBUG]`/`[HIERARCHY_DEBUG]`/`[QUERY_PATH_DEBUG]`; stderr
  reached ~2.5 GB for one prompt.
- Owner session: `ses_88396fce952e470aa1706b43987cec5d`, dir
  `/home/matrillo/apps/c-cpp-projects`, config
  `c-cpp-projects/opencode.jsonc` profile `deepseek-experiment`
  (`opencode-go/deepseek-v4.1-flash`, `tokenBudget: 400`).

Root-cause pointers:
- `crates/opencode-scopemux/src/supervisor.rs:348` (`acquire`) blocks on
  `init_rx.recv()` at `:456` while `worker_main` → `build_initial` parses.
- `crates/opencode-scopemux/src/provider.rs:94` calls `shared_registry().acquire`
  synchronously inside async `retrieve`.
- `crates/opencode-session/src/prompt.rs:469` awaits `retrieval::retrieve`
  before the user message/model request proceeds.
- `crates/opencode-types/src/workspace.rs:94` `EXCLUDED_DIRS` lacks `vendor`.
- `scripts/package-native-artifacts.sh:87` builds with dev profile;
  `scripts/fetch-scopemux-core.sh` pins core at
  `2a642c10534feb62edb1f6d3f5ba72d375499ce4`.

## Dependency Order

- Explicit dependencies: none (neither card names the other as a hard blocker).
- Inferred: **BUG-112 → BUG-116** for sequencing/measurement. The log flood
  dominates map-build time and stderr; fixing `BUG-112` first gives clean
  latency numbers and QA logs. `BUG-116` can be developed in parallel but should
  merge after (or together with) `BUG-112`.
- `SCOPE-020` (owner-QA gate) remains blocked by these defects; do not move
  ScopeMux cards or `DECISION-*` forward in this handoff.

## PR Plan

| PR | Board Items | Branch | Why this grouping | Merge rule |
|---|---|---|---|---|
| 1 | `BUG-112` | `bug/BUG-112-scopemux-core-logging` | Native artifact/build + adapter logging is one coherent surface; no runtime behavior change | Merge first (or batch with PR 2 if both green) |
| 2 | `BUG-116` | `bug/BUG-116-scopemux-map-build-nonblocking` | Supervisor + retrieval fallback + discovery exclusion must land together to satisfy "turn completes" + "vendor excluded" | Merge after PR 1, or same batch when PR 1 is merged |

Every PR title/body must reference its board item ID (PR 1: `BUG-112`; PR 2:
`BUG-116`). Branch from `development`.

## Merge Target

All implementation PRs in this handoff target `development`. The purpose is to
land dev work there so QA and testing happen on `development`. This handoff does
not define deployment to `main`.

## Merge Strategy

- PR 1 (`BUG-112`) may merge independently once its checks pass.
- PR 2 (`BUG-116`) may merge once PR 1 has merged (recommended) or may stay open
  and batch-merge with PR 1 if both are green and reviewed together.
- Conditions for separate merges: each PR still passes its own tests plus
  `cargo fmt --all --check` and the relevant crate tests.
- Conditions for batch merge: both PRs touch `crates/opencode-scopemux` and
  `BUG-116`'s QA must be measured without the log flood; merge as a batch into
  `development`, then run QA once on the merged result.

## Implementation Requirements (summary; full detail on the cards)

### BUG-112

1. Inspect pinned core + artifact build to locate where verbose logging is
   enabled; rebuild/package with production log level (warning/error) or omit
   per-node/per-file debug + INFO paths.
2. Expose a default-off scoped log control from the Rust adapter (e.g.
   `OPENCODE_SCOPEMUX_LOG=debug`) and route core logs through `tracing` instead
   of unbounded raw stderr.
3. Determine whether `Attempt to free untracked memory` is benign; silence it
   below warning or fix in core + bump pin. Record finding on card.
4. Bound/rotate server stderr.
5. Verify from the packaged binary, not just `cargo run`.

### BUG-116

1. Never block the prompt turn on initial map build. Run `acquire`/
   `build_initial` via `spawn_blocking` (or make the supervisor async); wait at
   most a short timeout (default **5 s**, env
   `OPENCODE_SCOPEMUX_BUILD_TIMEOUT_MS`) for the map to be ready; on timeout/error
   return provider-unavailable so `retrieval::retrieve` falls back to generic and
   the turn completes. Keep the worker building in the background for later turns.
2. Report freshness (`Unknown`/`Lagging`/`Fresh`) instead of silent blocking.
3. Add `vendor` to `EXCLUDED_DIRS` (`crates/opencode-types/src/workspace.rs:94`)
   and test that `vendor/` files are not discovered (map discovery drops from
   ~1,112 to ~74 files on the repro workspace).
4. Record the fallback reason (`ProviderUnavailable`/timeout) and keep
   `retrieval provider selected` accurate (`provider=generic`, profile recorded).
5. Tests: slow/unready map build → generic fallback and turn completes; `vendor/`
   excluded; build runs off the async runtime thread.

## QA Notes

QA happens on `development` after merge. Use the agent-driven harness (never ask
the owner to click through the TUI):

- `scripts/scopemux-qa-server.sh` (attach) and
  `scripts/scopemux-qa-check.sh` (detach check; reads
  `retrieval provider selected provider=...` from the server log). The QA server
  pins `ollama/qwen3:30b`; the built-in Qwen experiment profile activates ScopeMux
  when the workspace has no `workspaceIntelligence` section. To test the
  deepseek profile, use a workspace `opencode.jsonc` with the
  `deepseek-experiment` profile and prompt with
  `model: opencode-go/deepseek-v4.1-flash`.
- **Regression for BUG-116:** create a workspace with a small vendored tree
  (e.g. copy `c-alpha-bank/src/account.c` plus a `vendor/` dir of `.c` files and
  `vendor/curl`-like files), send a file-seeded prompt, and assert:
  - the `retrieval provider selected` line appears within the bounded timeout
    (Scopemux when ready, else `provider=generic` with fallback reason),
  - the assistant message is eventually produced (or the turn is not stuck in
    retrieval),
  - `vendor/` files are not parsed into the map.
- **Regression for BUG-112:** capture server stderr for the same prompt; assert
  no debug/INFO spam and that stderr stays bounded (no multi-GB log); check the
  packaged artifact/binary.
- Also run: `cargo fmt --all --check`, `cargo check --workspace`,
  `cargo test -p opencode-scopemux --features native`,
  `cargo test -p opencode-types`, and the relevant `opencode-session` tests.
- Record commands, commit, binary, log path, and observed signal on each card;
  keep cards in `qa` until verified on `development`.

## Branch Cleanup

After all PRs in this handoff are merged into `development`:

- Delete local branches: `bug/BUG-112-scopemux-core-logging`,
  `bug/BUG-116-scopemux-map-build-nonblocking`.
- Delete the corresponding remote branches.
- Do not delete branches for still-open PRs or unrelated branches.

## Execution Sequence

1. Confirm `git branch --show-current` is `development` and worktree clean.
2. Read `BUG-116` and `BUG-112` in full plus
   `invariants/workspace-intelligence.md` and `wiki/workspace-intelligence.md`.
3. **PR 1 (`BUG-112`):** branch `bug/BUG-112-scopemux-core-logging`; inspect the
   pinned core + artifact build, silence production logging, add the default-off
   adapter log control, resolve the `untracked memory` warning, rebuild the native
   artifact, verify from the packaged binary. Commit, open PR to `development`,
   merge when green.
4. **PR 2 (`BUG-116`):** branch `bug/BUG-116-scopemux-map-build-nonblocking`;
   implement the non-blocking bounded build + generic fallback + `vendor`
   exclusion + tests. Commit, open PR to `development`, merge when green (or
   batch with PR 1 when both are ready).
5. Run `scopemux-self-qa` on the merged `development` build: reproduce the
   original c-cpp-projects prompt and the vendored-tree regression, capture the
   provider signal, stderr volume, and assistant completion. Record evidence on
   both cards, move them to `qa`, and update `SCOPE-020` (still owner-gated).
6. Clean up the two branches (see Branch Cleanup) and mark this handoff
   `complete` with `updated` refreshed.

## Progress Note (2026-12-16)

Stopped before implementation for handoff (`status` remains `open`; no PRs
opened, neither card changed lane):

- Read this handoff, `BUG-116`, `BUG-112`,
  `invariants/workspace-intelligence.md`, and `wiki/workspace-intelligence.md`
  in full.
- Completed source inspection for `BUG-112` (findings recorded on the card):
  pinned core defaults to `LOG_INFO` and emits `[QUERY_DEBUG]` etc. via
  `log_info` straight to stderr; `memory_debug` is uninitialized in the Rust
  native path, causing benign per-free `Attempt to free untracked memory`
  warnings; server stderr goes to `server.log` with no cap/rotation.
- Confirmed the `BUG-116` blocking path in
  `crates/opencode-scopemux/src/{provider,supervisor}.rs`,
  `crates/opencode-session/src/{prompt,retrieval}.rs`,
  `crates/opencode-types/src/workspace.rs`, and the QA scripts.
- No code changes were made; only these wrap-up board/handoff notes were
  committed.
- Next action: start PR 1 on `bug/BUG-112-scopemux-core-logging` from
  `development` in a fresh worktree (the main checkout may be occupied by
  another session), then PR 2 on `bug/BUG-116-scopemux-map-build-nonblocking`.

## Closeout (2026-12-16)

- PR 1 `BUG-112`: merged as #282 (`38fc29d`), branch deleted.
- PR 2 `BUG-116`: merged as #283 (`dc162fe`), branch deleted.
- Upstream `scopemux-core` fixes merged (#38 logging/memory-debug, #39 direct
  debug prints, #40 C compliance return code); pinned revision bumped to
  `b116e1e876088958128b07d23f3822ae7a8b1f5c`.
- QA run on merged development packaged release: ScopeMux ready and forced
  timeout fallback both completed turns; `provider=scopemux profile="deepseek-experiment"
  ... candidates=18` and `provider=generic ... fallback_reason="provider_unavailable"`
  were observed; vendor/ excluded; server log bounded at ~5 KB with zero core
  debug/warning spam. Full evidence is recorded on `BUG-116` and `BUG-112`.
- `BUG-116` and `BUG-112` moved to `qa`; `SCOPE-020` updated and remains
  owner-gated in `todo`; no other ScopeMux/`DECISION-*` cards advanced; no
  deployment to `main`.
- Local and remote `bug/BUG-112-scopemux-core-logging` and
  `bug/BUG-116-scopemux-map-build-nonblocking` branches removed.

## Next Agent Instructions

**Current state:** H-032 is complete on `development` (`5d99ea2`): PR #282
(`38fc29d`, BUG-112) and PR #283 (`dc162fe`, BUG-116) are merged; upstream
`scopemux-core` pin is `b116e1e876088958128b07d23f3822ae7a8b1f5c`. Both cards
are in `boards/qa`; `SCOPE-020` is still `todo` and owner-gated.

**Start here:** read `boards/qa/BUG-116-...md`, `boards/qa/BUG-112-...md`, and
`boards/todo/ScopeMux live-usage and owner-QA gate.md`.

**Verify:** use the merged development packaged binary, not a stale worktree
target:

```bash
git fetch origin development
git log --oneline -3 origin/development   # expect 5d99ea2 or descendant
SCOPEMUX_CORE_DIR="$HOME/apps/scopemux-core" bash scripts/fetch-scopemux-core.sh --check
# For packaging in a multi-worktree shared target, use a clean CARGO_TARGET_DIR so
# find_build_tree cannot pick a stale scopemux-core build tree:
SCOPEMUX_CORE_DIR="$HOME/apps/scopemux-core" CARGO_TARGET_DIR=/tmp/h032-native-target \
  bash scripts/package-native-artifacts.sh --no-fetch --out <dir>
SCOPEMUX_PREBUILT_DIR=<bundle> cargo build --release -p opencode-cli
# QA server workspace needs opencode.jsonc with deepseek-experiment profile and
# GET /config called once to prime CONFIG_STATE before scopemux-qa-check.sh.
scripts/scopemux-qa-server.sh --binary <release> --workspace <ws> --port 4098
curl -s http://127.0.0.1:4098/config >/dev/null
scripts/scopemux-qa-check.sh --url http://127.0.0.1:4098 --workspace <ws> \
  --file src/account.c --log /tmp/h032-qa-server.log --expect scopemux
```
Expect `provider=scopemux profile="deepseek-experiment" ... candidates>0` and
`fallback_reason="none"` for a ready map. Forced fallback:
`OPENCODE_SCOPEMUX_BUILD_TIMEOUT_MS=0` gives `provider=generic` with
`fallback_reason="provider_unavailable"` and the turn still produces an
assistant reply. QA logs stay ~5 KB with zero core debug/warning spam.

**Known issues:** `cargo test -p opencode-scopemux --features native` has two
pre-existing macOS failures (`native_provider_handles_absolute_file_seed`,
`unlink_removes_nodes`) reproduced on base `development`; CI native (Ubuntu)
passes. Generic fallback returns no retrieval candidate for `file://` seed
URLs (the attached file part still reaches the model and the turn completes).

**Gates:** `SCOPE-020` remains owner-gated (owner live daily-driver usage,
`scripts/qa/ort-qa.sh all` on shipped artifact, explicit sign-off). BUG-116 and
BUG-112 wait in `qa` until that owner verification; do not advance
`DECISION-*` or other ScopeMux cards.

**Do not:** deploy to `main`, move cards to `done` without QA/owner direction,
or claim QA from a stale shared build tree.

**References:** `boards/qa/BUG-116-scopemux-map-build-blocks-prompt-turn.md`,
`boards/qa/BUG-112-scopemux-core-unbounded-debug-logging.md`,
`boards/todo/ScopeMux live-usage and owner-QA gate.md`, `wiki/workspace-intelligence.md`.
