# opencode-cli

`opencode-cli` provides the workspace’s unified executable entrypoint (binary name: `opencode-modded-rust`).

## Command scope

- Start TUI
- Start or attach to server
- Run single tasks (`run`)
- Start, continue, inspect, and list status for task sessions (`task new|send|view|status`)
- Manage explicit CLI task targets (`task target`)
- Invoke session, model, MCP, debug, and other subcommands
- Generate OpenCommit-compatible commit messages (`oco`, also `opencode-modded-rust oco`)

## Top-level subcommands

As of `opencode-modded-rust --help` (2026-12-25):

- `tui`
- `attach`
- `run`
- `oco`
- `task`
- `models`
- `session`
- `stats`
- `db`
- `config`
- `auth`
- `agent`
- `debug`
- `mcp`
- `export`
- `import`
- `pr`
- `upgrade`
- `uninstall`
- `generate`
- `version`

### Hidden top-level subcommands

The following are retained and still invocable, but omitted from `--help` (`CLI-019`):

- `serve`
- `web`
- `acp`
- `github`

`serve` remains the supported local HTTP server entrypoint for an external supervisor such as Watchdog; hiding it from help does not change supervisor usage.

### `oco` (OpenCommit-compatible)

`oco` is a native ORT entry point for the OpenCommit workflow (parity baseline
`di-sukharev/opencommit` 3.2.19). The artifact ships an `oco` symlink beside
`opencode-modded-rust`, and the binary also dispatches on `argv[0]`, so a binary
or link named `oco` runs this command directly.

- `oco [--yes] [-c|--context <TEXT>] [--fgm] [git commit args...]` generates one
  message from the staged diff and commits it. Unknown arguments are forwarded
  to `git commit`.
- `$msg` (`OCO_MESSAGE_TEMPLATE_PLACEHOLDER`) in a forwarded argument is
  replaced by the generated message and that argument is not forwarded.
- `oco config get|set|describe <keys...>` reads and writes `~/.opencommit`.
  Precedence is process env > repo `.env` > `~/.opencommit` > defaults.
- `oco models [--provider <id>] [--refresh]` lists provider models and caches
  them for 7 days at `~/.cache/ort/oco-models.json`.
- `oco hook set|unset` manages a `prepare-commit-msg` hook (honours
  `core.hooksPath`) and preserves unrelated hooks.
- `oco commitlint get|force` reads a JSON commitlint config
  (`.commitlintrc`, `.commitlintrc.json`, or `package.json#commitlint`) and
  writes `.opencommit-commitlint` for `OCO_PROMPT_MODULE=@commitlint`.

Providers: `ollama`, `openai`, `anthropic`, `gemini`, `deepseek`, and
OpenAI-compatible endpoints (`OCO_AI_PROVIDER=openai` plus `OCO_API_URL`).

## Common options

### `opencode-modded-rust tui`

- `-m, --model <MODEL>`
- `-c, --continue`
- `-s, --session <SESSION>`
- `--fork`
- `--agent <AGENT>` (default: `build`)
- `--port <PORT>`, `--hostname <HOSTNAME>`

### `opencode-modded-rust run`

- `MESSAGE...`
- `--command <COMMAND>`
- `-f, --file <FILE>`
- `--format <default|json>`
- `--thinking`
- `--agent <AGENT>` / `--model <MODEL>`

### `opencode-modded-rust serve` (hidden from `--help`)

`opencode-modded-rust serve` is the supported local HTTP server entrypoint for an external supervisor such as Watchdog. It is omitted from top-level `--help` but remains fully supported.

- `--cwd <PATH>` selects the workspace/root before server startup.
- `--hostname <HOSTNAME>` selects the bind host. The default is `127.0.0.1`.
- `--port <PORT>` selects the bind port. The default CLI value resolves to `3000` for compatibility with existing local usage.
- `--startup-json` prints one machine-readable JSON line before the server begins accepting requests.

With `--startup-json`, supervisors should parse a line shaped like:

```json
{"event":"opencode.server.starting","mode":"serve","pid":12345,"bind_host":"127.0.0.1","port":3000,"url":"http://127.0.0.1:3000","health_url":"http://127.0.0.1:3000/health","workspace":"/repo/path"}
```

Readiness is established by polling `health_url` until the endpoint returns success. Stopping a supervised server is process supervision: terminate the process group or child process that produced the startup JSON line. ORT does not reuse or attach to unrelated stale servers for this path.

### `opencode-modded-rust task new|send|view|status`

Task commands talk to an explicit server/session target. They do not discover, start, reuse, or attach to a server implicitly, and they do not change normal `opencode-modded-rust`/`ort` TUI launch behavior.

- `task new [--server <URL>] [--stream] <PROMPT...>` creates a new session on the selected or provided server, submits the prompt through `POST /session/{id}/prompt`, then stores that acknowledged session as the workspace-local default task session.
- `task new [--server <URL>] < prompt.md` reads prompt text from stdin when available.
- `task send [--server <URL>] [--session <SESSION_ID>] [--stream] <PROMPT...>` submits a follow-up prompt to the explicit session override or selected default session through the canonical session prompt path.
- `task view [--server <URL>] [--session <SESSION_ID>] [--json]` prints the selected session transcript from the target server without opening the TUI.
- `task status [--server <URL>] [--session <SESSION_ID>] [--json]` reads `GET /session/status` from the selected or provided server, lists server sessions by default, and narrows to one session when `--session` is provided.
- `--server` and `--session` override the stored target for the current command only.
- A stale or unreachable selected target fails visibly instead of falling back to a different server or session.

### `opencode-modded-rust task target`

`task target` manages the explicit default server/session pointer used by future CLI task commands. It does not change normal `opencode-modded-rust`/`ort` TUI launch behavior and does not implicitly discover or reuse servers.

- `list --server <URL>` live-checks explicitly provided server candidates and prints their root sessions when reachable.
- `select --server <URL> [--session <SESSION_ID>]` verifies the server, verifies the session when provided, and stores the workspace-local default target in `.opencode/task-target.json`.
- `show` prints the stored target and live-checks whether the server/session is still available.
- `clear` removes only the stored task target pointer.

Explicit task command options such as `--server` and `--session` override this selected target for `task new`, `task send`, `task view`, and `task status`.

### `opencode-modded-rust debug scopemux-queries`

Resolves the Tree-sitter query directory used by the native ScopeMux provider and prints
its path. Native builds embed the query set and materialize it under the user cache on
first use, so the printed path works without a checkout, build tree, or native artifact
cache. An explicit `SCMU_QUERIES_DIR` that points at a directory takes precedence; the
command exits non-zero when no usable query set is available.

### `opencode-modded-rust debug perf`

Read-only query and summary over the local performance-telemetry JSONL store written by
`FUTURE-PROOFING-018` (`store_path()`, overridden by `OPENCODE_PERF_TELEMETRY_PATH` or
`--path`). It never writes to the store, reads transcripts/SQLite, or contacts the
archive.

Options:
- `--path <FILE>` selects the JSONL file; otherwise the env/default local path is used.
- `--record-type <turn|tui|runtime|task>` defaults to `turn`; `task` records are the
  `SCOPE-008` downstream task-outcome snapshots emitted when task state changes.
- `--session <ID>`, `--hostname <HOSTNAME>`, `--task-id <ID>`,
  `--provider <scopemux|generic|none>`, `--activated <true|false>`,
  `--fallback-reason <LABEL>`, `--skip-reason <LABEL>`, `--freshness <LABEL>`,
  `--profile <NAME>`, and `--representation <LABEL>` filter matching samples.
- `--since <RFC3339|UNIX_SECONDS>` keeps samples with `created_at` at or after the value.
- `--format <summary|json|jsonl>` defaults to a compact human summary; `json` emits the
  stable summary object (`sample_count`, `parse_error_count`, `by_*` count maps,
  `by_task_stage`/`by_task_verification_status`/`by_task_review_status`/
  `by_task_reopened`, a `tasks` map joining retrieval usage to the latest recorded task
  outcome, `retrieval_latency_ms`/`turn_latency_ms` nearest-rank p50/p95/max, candidate
  and token stats), and `jsonl` prints matching parsed samples one per line.
- When matched samples include `record_type = "runtime"` records (for example
  `--record-type runtime`), the summary also carries `runtime_sample_count`,
  `cap_breach_count`, and `by_hostname`: per-host runtime/memory rollups
  (`server_rss_mb`, `plugin_child_rss_mb`, and `total_rss_mb` p50/p95/max;
  `server_peak_rss_mb_max`; `server_swap_mb_max`; `active_session_count` stats;
  `loaded_session_count_max`; `loaded_history_bytes_max`; observed
  `session_memory_max_mb_max`; and `by_active_session_count` concurrency buckets with
  the same RSS stats). The compact summary prints one `host <hostname>:` line and one
  `host <hostname> active=<n>:` line per concurrency bucket. This is the evidence
  surface for per-host max active ORT session limits
  (`docs/per-host-session-limits.md`).

A missing file yields a zero-sample summary with exit 0; malformed/truncated/blank lines
are skipped and counted in `parse_error_count`; unreadable/non-file paths exit non-zero.
The retrieval fields are additive (`SCOPE-023`/`SCOPE-024`/`SCOPE-008`) and remain
text-free; `SCOPE-008` adds provider version, map schema version, max confidence,
plan-signal count, and the task/outcome join labels.

Examples:

```bash
opencode-modded-rust debug perf --session ses_123 --format json
opencode-modded-rust debug perf --provider scopemux --freshness stale --format jsonl
opencode-modded-rust debug perf --activated false --skip-reason no_objective
opencode-modded-rust debug perf --task-id task_123 --record-type turn --format json
```

### `opencode-modded-rust debug perf-export`

Write a governed, minimized JSONL export of matching retrieval/outcome telemetry
(`SCOPE-008`). The first line is an `export_manifest` recording schema
(`retrieval-export/v1`), policy version (`decision-log-egress/2026-10-24`),
sensitivity tier, training flag, retention days, and `delete_after_ms`; each following
line keeps only the allowlisted text-free fields and drops host-identifying paths
(`directory`, `hostname`, `target_endpoint_host`). Export files are created with
owner-only permissions.

Options: the same `--path`/filter flags as `debug perf` (including `--hostname`) plus
- `--out <FILE>` (required), `--sensitivity <public|internal|sensitive>` (default
  `internal`), `--training` (marks a fine-tune export), and `--local-only`.
- Policy enforcement: `secret` is never exported; `sensitive` is excluded from
  non-local training exports; retention is 90 days for `public`/`internal` and 30 days
  for `sensitive`.

Example: `opencode-modded-rust debug perf-export --task-id task_123 --out const/retrieval-export.jsonl --sensitivity internal`

### `opencode-modded-rust debug perf-prune`

Delete matching local retrieval telemetry records (`SCOPE-008`) and append a text-free
deletion tombstone (`retrieval-deletion/v1`) beside the store (`deletions.jsonl`). It
requires at least one selector, preserves malformed lines, rewrites atomically with
owner-only permissions, and logs only scope/reason/counts, never content.

Options: `--path <FILE>`, `--session <ID>`, `--task-id <ID>`,
`--older-than <RFC3339|UNIX_SECONDS>` (deletes samples created before the cutoff),
`--reason <TEXT>`, and `--exports-dir <DIR>` (also removes `.jsonl` exports whose
manifest `delete_after_ms` has passed).

## Source entrypoint

- `crates/opencode-cli/src/main.rs`

## Development notes

- After changing subcommand behaviour, update `--help` and then the docs
- Prefer consistent naming between CLI args and server/config fields

## Validation

```bash
cargo check -p opencode-cli
./target/debug/opencode-modded-rust --help
./target/debug/opencode-modded-rust task --help
./target/debug/opencode-modded-rust task target --help
cargo test -p opencode-oco
./target/debug/opencode-modded-rust oco --help
```
