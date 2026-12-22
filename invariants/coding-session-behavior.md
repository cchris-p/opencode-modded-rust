# Coding-Session Behavior Invariants

- An agentic coding session must behave like the reference OpenCode coding agent, not like a plain chat completion.
- Every agentic model request in a coding session must carry all of: the resolved agent identity (defaulting to `build`), the model-appropriate agent system prompt, the workspace/environment context block, and the agent's permission-filtered tool set.
- A session request that omits the system prompt, the environment block, or the tool set is a defect, never a valid coding-session state.
- System prompt, environment, and tool resolution must happen per request from durable session state and repository information, mirroring the reference resolution path, rather than being left to caller-supplied per-message extras.
- The TUI/server prompt path and the CLI prompt path must both attach the agent system prompt, environment context, and tools; neither path may silently degrade into a bare chat request.
- The runtime must not rely on a provider auto-injecting tools or a default system prompt; tool and system attachment is the session layer's responsibility for every provider.
- Session persistence must round-trip the resolved agent, model, and tool context so that a resumed session reconstructs the same agentic behavior instead of losing context.
- Tool-call execution must enforce permission decisions from the merged agent and session ruleset before prompting or running: `Allow` runs without prompting, `Ask` prompts, `Deny` returns an error to the model. Tool execution must never prompt unconditionally for every invocation.
- Tool attachment must be gated on the resolved model's actual tool-calling capability; a model that cannot call tools is handled explicitly and visibly, not handed a dead tool set.
- A model that is not capable of tool calling must be gated explicitly and visibly; it must not cause a coding session to silently run without tools or environment context.
- Tool-call execution must remain reachable end-to-end: once tools are declared on a request, the registry must be able to execute them and return results into the same session.
- The session prompt loop is a single source of truth for agentic request construction; duplicate parallel loops that drift in behavior are a defect.
- Every run must reach a terminal state: a run may never leave a session indefinitely `busy`/`active` without a durable terminal record. This holds for normal completion, provider error, abort, wall-clock timeout, and a panicking run.
- Abort must interrupt the in-flight run even when it is parked on an await that does not observe the prompt token; the run is cancelled and finalized rather than left wedged.
- A run that ends abnormally must resolve every tool call that never produced a result into a durable error result, so the transcript stays provider-valid and resumable.
- A single provider step must be bounded against a silent stall by a provider-level idle timeout matching opencode vanilla's default. Whole-run and whole-step wall-clock caps are **opt-in** (`OPENCODE_RUN_TIMEOUT_MS`, `OPENCODE_STREAM_BUDGET_MS`): opencode vanilla has no such caps, so ORT must not impose one by default. When a cap is configured and fires, the run must still finalize with a durable terminal record.
- Session compaction is exclusively user-initiated via `/compact`. ORT must never compact automatically for any reason — not proactively on token/char thresholds, not reactively on provider overflow, and not by silently pruning tool results. This is an unconditional invariant, not a configurable default; `compaction.auto`/`compaction.prune` and `OPENCODE_DISABLE_AUTOCOMPACT`/`OPENCODE_DISABLE_PRUNE` are inert legacy settings.
- Bash permission parsing must be total: parsing any command, including malformed or very short command nodes, must never panic.
