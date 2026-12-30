# Runtime Lifecycle Invariants

Canonical current/target behavior for the CLI/TUI launch, detach, attach, and session lifecycle:
`wiki/cli-surface.md`.

## Scope

- Covers runtime ownership of lifecycle state, explicit stage transitions, and the rule that leaving a
  session view never cancels background execution.
- Covers `ort` TUI launch and the explicit `/detach` + `opencode attach` reattachment paths.
- Sources: `crates/opencode-cli/src/main.rs` (`LocalTuiServer`),
  `crates/opencode-tui/src/app/app.rs` (`TuiExit` exit mapping),
  `crates/opencode-tui/src/command.rs` (`/detach`),
  board items `CLI-003`/`CLI-004`/`CLI-005` (`done`), and `wiki/cli-surface.md`.

## Invariants

- The runtime owns lifecycle state transitions.
- The model may make bounded decisions inside the runtime, but it does not control the overall workflow.
- Tasks move through explicit system-defined stages.
- Exiting a session view must not implicitly cancel active session execution.
- A user must be able to leave and later revisit a running session while the runtime continues advancing that session in the background.
- `--continue` resumes the last **exited** root session: the most recently exited session whose last turn reached a durable terminal state and that has no active run. A still-running session (active run/prompt: `busy`, `queued`, `retrying`) is never an eligible implicit `--continue` target, even when its `updated_at` is newer. Among eligible exited sessions, recency follows their last durable activity; a running session's in-flight updates must never outrank them.
- Explicit `--session <id>` (and explicit attach) is the only way to target a running session; both direct-store CLI resolution and server-backed resolution must enforce the same exited-session rule for `--continue`.
- Completion state may only be reached through explicit verification.
- Every `ort` launch starts a fresh local server for the activated workspace; a prior server must not be
  implicitly reused, and reattachment is explicit (`opencode attach <url>` / `ort --attach <url>`).
- Only an explicit user detach leaves the launched server alive; normal exit terminates it.
- Same-workspace server attach/reuse is resolved **NO-GO** (`CLI-005`, done 2026-09-26):
  reattachment is always explicit. This is permanent, not conditional. Rationale: the Cline-copied
  CLI contract is explicit-target (`CLI-001` forbids implicit discovery/start/reuse); the headless
  workflow already works via `opencode serve`/`/detach` + `opencode task target select --server` +
  `opencode attach <url>`; and every auto-detect/prompt variant needs the persisted server record
  `CLI-003` deleted after `FEAT-002`/`FEAT-014` caused stale-server QA traps (`BUG-003`/`BUG-011`).
  Do not reintroduce implicit discovery or reuse.

