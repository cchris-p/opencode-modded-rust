# Harness Benchmarking: ORT vs External Agent Harnesses

Status: canonical method (v1, 2026-12-24)

Program: `BENCH-001`

Related: `FUTURE-PROOFING-007`, `RESEARCH-010`, `EVAL-001`,
`wiki/agent-evaluation-strategy.md`, `agent-benchmarks` `PROGRAM-001`.

## Purpose

Define the repeatable method for measuring the `opencode-modded-rust` (ORT)
harness against external agent harnesses, including vanilla `opencode`, while
holding the model and task constant. This document is the canonical method for
the program. It is planning and measurement guidance, not a product invariant
and not an evaluation track.

The question this program answers is not "which model is best." It is:

- Which completion, cost, latency, and recovery differences come from the
  harness?
- Which come from the model?
- Which come from the execution environment?
- Where is ORT actually better than a minimal baseline, and where is the extra
  complexity not justified?

## The benchmark result is the treatment

A benchmark result is a property of a treatment, not of the model alone:

```text
result = tasks x model x harness x execution environment x evaluator
```

Changing any factor can change the result even when the other factors are held
constant.

| Layer | Responsibilities |
| --- | --- |
| Model | Reasoning, planning, code generation |
| Agent harness | Context management, tool execution, prompts, retries, memory, error recovery, lifecycle |
| Execution environment | OS image, kernel, CPU, RAM, disk, filesystem, networking, container runtime, resource enforcement |

A score without a pinned treatment is not evidence. Record every factor and
attribute findings to the correct layer.

## Boundary: benchmark comparisons are not evaluation tracks

The cross-repo policy in `~/standards/docs/evaluation-conventions.md` separates:

- **tracks** — how we evaluate (ORT sessions, raven-1),
- **goals** — why we evaluate (`product-improvement`, `fine-tuning`),
- **promotion/application** — what acts on findings (task packs, model arms,
  ORT efficiency changes).

This program is **promotion/application measurement**, not an evaluation track.
Its "harness", "product", and "infrastructure" comparison axes are benchmark
arms, not new evaluation tracks. Do not redefine, subsume, or contaminate the
ORT sessions or raven-1 tracks with benchmark steps.

General model-evaluation task packs and the Inspect-based suite stay with
`~/apps/agent-benchmarks` (`PROGRAM-001`). This program owns the ORT-specific
harness comparison, the ORT Harbor integration, and the ORT product conclusions.
Task packs, run-record schemas, and reports are shared by reference where they
are compatible; they are not duplicated with divergent definitions.

**Program placement (settled 2026-12-24).** The program is contained in this
repo for v1; there is no separate benchmark repo. The ORT Harbor adapter, pinned
job configs, and reports live here. Revisit placement only when a second
product/harness reuses the adapter or runner, the suite becomes a standing
platform with scheduling/CI and multiple maintainers, shared task packs or
run-record schemas diverge from `agent-benchmarks`, or the local scripts start
owning product behavior or non-benchmark secrets. Prefer moving into
`agent-benchmarks` first; create a separate repo only if independent
release/CI/access is required and `agent-benchmarks` is the wrong owner.

## What the external evidence establishes

### Same model, different harness

Terminal-Bench 2.0 reports the following results from its comprehensive table
(`arXiv:2601.11868`, Table 2). These are resolution rates with the paper's
reported confidence intervals:

| Model | Agent harness | Resolution rate | Input tokens | Output tokens |
| --- | --- | ---: | ---: | ---: |
| GPT-5.2 | Codex CLI | 62.9% +/- 3.0% | 137.5M | 2.3M |
| GPT-5.2 | Terminus 2 | 54.0% +/- 2.9% | 12.4M | 2.6M |
| Claude Opus 4.5 | Terminus 2 | 57.8% +/- 2.5% | 3.9M | 1.3M |
| Claude Opus 4.5 | Claude Code | 52.1% +/- 2.5% | 256.9M | 0.8M |
| Claude Opus 4.5 | OpenHands | 51.9% +/- 2.9% | 151.4M | 1.4M |

Terminal-Bench 2.0 contains 89 tasks and is run through Harbor. The important
readings are:

- A first-party harness is not automatically the best harness for its own
  model. Claude Code scores below Terminus 2 on Claude Opus 4.5 in this run.
- The spreads are large enough to matter and are reported with confidence
  intervals; a sub-3-point difference is not a decisive win.
- Success rate alone hides enormous efficiency differences. At the same model,
  input-token counts differ by more than 30x across harnesses. Cost per
  successful task and token efficiency must be reported next to success.

These are external reference points, not an ORT ranking. Do not transplant a
rank from another run.

### Harness configuration is a first-class variable

Harness-Bench (`arXiv:2605.27922`, v2) evaluates representative harness
configurations across multiple model backends under shared task environments,
budgets, and evaluation protocols, while preserving each harness's native
execution behavior. The paper reports 106 sandboxed tasks and 5,194 execution
trajectories. Its finding is directly relevant:

> Agent capability should be reported at the model-harness configuration level
> rather than attributed to the base model alone.

Harness-Bench also records final artifacts, execution traces, usage statistics,
and validator outputs, so it can diagnose process quality and failure behavior,
not only completion. Use it as a diagnostic reference and as a candidate
external benchmark. Do not claim an ORT rank from someone else's run.

### Infrastructure is part of the test

Anthropic's "Infrastructure noise in agentic coding evals" (2026-02-05) held the
Claude model, harness, and task set constant while varying container resource
configuration across six settings. It found:

- The gap between the most- and least-resourced setups on Terminal-Bench 2.0
  was **6 percentage points** (`p < 0.01`).
- Infrastructure error rates fell monotonically from **5.8% at strict
  enforcement** to **0.5% when uncapped**.
- Up to roughly 3x headroom, extra resources mostly fixed infrastructure
  reliability; scores stayed within noise (`p = 0.40`).
- Above 3x, success rates climbed faster than infrastructure errors declined:
  tasks could use approaches that only work with generous resources.
- On SWE-bench, scores were 1.54 percentage points higher at 5x RAM than at 1x.

Anthropic's recommendation is to specify both a guaranteed allocation and a
separate hard ceiling per task, calibrated so scores at the floor and ceiling
fall within noise. It also recommends treating leaderboard differences below
3 percentage points with skepticism until the eval configuration is documented
and matched.

This evidence is about **resource enforcement and infrastructure provisioning**,
not an "OS brand" effect. OS image, kernel, CPU model, filesystem, and container
runtime remain variables to measure, not assume. The user-facing hypothesis that
"the base performance of the OS matters" is reasonable, but it is not
established by this study; the program must test it explicitly.

## Comparison axes

Do not mix axes in one ranking. Each run declares exactly one axis.

| Axis | Held constant | Variable under test | What a win means |
| --- | --- | --- | --- |
| Harness | Model/provider/version, tasks, environment, budget, evaluator | Agent harness | Harness engineering improved the result |
| Product | Tasks, environment, budget, evaluator | Complete agent product | The product, with its own model/settings, performed better |
| Infrastructure | Model, harness, tasks, budget, evaluator | Execution environment | The environment changed the measured result |

A product-axis result cannot be attributed to harness engineering when the
product controls the model, reasoning effort, tools, or hidden prompts. Such
products belong under the product axis unless equivalent model settings can be
guaranteed.

## Candidate pool

Harbor's pre-integrated list is the starting registry. As of 2026-12-24 it
includes `opencode`, `opencode-v2`, `codex`, `claude-code`, `gemini-cli`,
`cursor-cli`, `copilot-cli`, `openhands`, `goose`, `cline-cli`, `aider`, `pi`,
`terminus-2`, `mini-swe-agent`, `hermes`, `openclaw`, and others. ORT is **not**
a built-in Harbor agent and needs a custom integration.

| Candidate | Category | Harbor integration | Role |
| --- | --- | --- | --- |
| ORT (`opencode-modded-rust`) | Model-agnostic product harness | Custom `BaseInstalledAgent` | Candidate under test |
| vanilla `opencode` | Model-agnostic product harness | `opencode` | Direct product baseline |
| `opencode-v2` | Model-agnostic product harness | `opencode-v2` | Separate product baseline; choose deliberately |
| Codex CLI | First-party coding agent | `codex` | Strong first-party harness |
| Claude Code | First-party coding agent | `claude-code` | Strong first-party harness |
| Gemini CLI | First-party coding agent | `gemini-cli` | Third first-party harness |
| Cursor CLI | Commercial coding agent | `cursor-cli` | Commercial product arm |
| GitHub Copilot CLI | Commercial coding agent | `copilot-cli` | Commercial product arm |
| OpenHands | Open-source agent | `openhands` | Open-source comparison |
| Goose | Open-source agent | `goose` | Open-source comparison |
| Cline | Coding agent | `cline-cli` | Editor-adjacent comparison |
| Aider | Coding assistant | `aider` | Minimal edit-loop comparison |
| Pi | Minimal agent harness | `pi` | Minimal baseline |
| Terminus 2 | Benchmark baseline | `terminus-2` | Neutral benchmark baseline |
| Mini-SWE-Agent | Minimal benchmark baseline | `mini-swe-agent` | Cheapest baseline |
| Hermes Agent | General-purpose agent | `hermes` | Wider candidate |
| OpenClaw | General-purpose agent | `openclaw` | Wider candidate |

The first comparison must include at least one minimal baseline (Terminus 2 or
Mini-SWE-Agent) and vanilla `opencode`. A sophisticated harness has to beat a
simple agent loop before its extra complexity is justified.

Do not assume every harness supports every model. Select a model that is
available at a pinned version across the chosen harnesses, or move unsupported
pairs to the product axis.

## Runner: Harbor

Harbor is an open-source framework for evaluating and optimizing agents in
container environments. It is the runner used by Terminal-Bench 2.0, it
supports many agents already, and it exposes the two integration interfaces ORT
needs:

- `BaseInstalledAgent` — Harbor installs and runs the agent CLI inside the task
  environment. This is the preferred path for ORT.
- `BaseAgent` — the agent loop runs outside the environment and controls it
  through `BaseEnvironment`. Use this only if ORT cannot run inside the sandbox.

A minimal comparison command looks like this, with the same model and dataset
version:

```bash
harbor run -d terminal-bench@2.0 -a codex -m openai/gpt-5.2 -k 3
harbor run -d terminal-bench@2.0 -a opencode -m openai/gpt-5.2 -k 3
harbor run -d terminal-bench@2.0 -a ort.agents:OrtAgent -m openai/gpt-5.2 -k 3
```

`-d` selects a Hub dataset, `-a` selects the agent, `-m` selects the model,
`-k` sets attempts per task, and `-n` sets concurrency. Use a version-controlled
job config for the real comparison; CLI flags are for smoke tests. Harbor's
`--print-config` and the job's `config.json` are part of the evidence.

### ORT integration requirements

As of 2026-12-24 Harbor lists `opencode` and `opencode-v2`, but not `ort`.
`BENCH-002` owns the adapter. It must:

- Prefer `BaseInstalledAgent` and run the ORT CLI inside the sandbox.
- Pin the ORT release/commit. Use a downloaded artifact or a pre-built image
  with `skip_install=true`; never auto-update during a benchmark.
- Run non-interactively with the canonical one-shot path
  (`opencode-modded-rust run ...` or the documented headless `task`/`run`
  surface), never the TUI.
- Use a clean workspace and a benchmark-owned config. Do not inherit user
  config, sessions, plugins, or host state.
- Declare provider authentication through Harbor's auth resolution where
  possible. Do not hardcode keys or silently rebuild provider slugs.
- Record the exact binary version/commit and every ORT flag that affects
  behavior.
- Capture usage and trajectory data after the run. Prefer ATIF if the adapter
  can produce it; otherwise preserve the native transcript and usage record.
- Run a `hello-world` smoke test before any Terminal-Bench trial.

Decide explicitly which ORT capabilities are part of the "product under test"
and which are disabled for harness isolation. ScopeMux, retrieval, perf
telemetry, plugins, auto-update, and TUI behavior can each change the result;
record their on/off state.

### Vanilla `opencode` baseline

Use Harbor's `opencode` integration, pinned to a recorded version and config.
`opencode-v2` is a different product surface; do not treat it as the same
baseline. The baseline must receive the same task instruction, model, budget,
and environment as ORT.

## Benchmark portfolio

Terminal-Bench alone is not enough to establish general harness quality.

| Benchmark | Measures | First use |
| --- | --- | --- |
| Terminal-Bench 2.0 | Terminal operations and technical tasks; 89 tasks; Harbor-native | Primary first comparison |
| Harness-Bench | Harness configuration effects across models; 106 tasks; diagnostic traces | Second-domain diagnostic |
| SWE-bench | Real repository patch tasks | Repository-scale slice |
| OSWorld | Desktop and GUI interaction | Later, only if GUI capability is in scope |
| ORT task pack | Repo-specific daily-driver work (`FUTURE-PROOFING-007`) | Product-fit slice |
| RuneBench | Adversarial MCP/long-horizon loop (`RESEARCH-010`) | Capability/stability probe |

Start with a bounded, representative Terminal-Bench slice (for example 30
tasks) and expand only after the pipeline is reproducible. Do not generalize a
harness claim from one benchmark.

## Environment and OS measurement

Measure the execution environment independently:

| Tool | Measurement |
| --- | --- |
| `hyperfine` | Command execution latency |
| `fio` | Filesystem I/O performance |
| `sysbench` | CPU and memory performance |
| `iperf3` | Network throughput |
| `pidstat` | Process resource utilization |
| `perf` | CPU and kernel performance counters |

Record the environment fingerprint for every run:

- OS image and version, kernel, libc, container runtime, sandbox provider.
- CPU model/architecture, core count, RAM, disk type.
- Network policy and egress behavior.
- Resource floor (guaranteed allocation) and hard ceiling.
- Harness version/commit and task/dataset version.

Decompose wall-clock execution time where possible:

- model inference,
- tool execution,
- harness processing,
- network overhead,
- sandbox initialization.

Do not double-count overlapping operations. ORT's local perf surface
(`opencode-modded-rust debug perf`) and session records provide harness-side
per-turn timings, tokens, and retrieval labels. Use them as supporting evidence,
not as the benchmark score itself.

## Experimental controls

Before a comparison counts, pin and record:

- exact model version, provider, and endpoint; no silent alias or routing drift,
- reasoning effort, sampling parameters, and maximum output,
- wall-clock, token, and monetary budget,
- task/dataset version and any task filters,
- harness version/commit and all behavior-affecting flags,
- CPU architecture and allocation, RAM floor and ceiling, OS image/kernel,
- concurrency, retries, timeouts, and external tool availability,
- evaluator version and scoring rules,
- fresh sandbox per attempt, randomized candidate order, and repeat count.

Run each task multiple times and report confidence intervals. Prefer paired
per-task differences between harnesses to remove between-task variance.
Pre-register the success threshold and decision rule before looking at results.
A difference below roughly 3 percentage points is not a win unless the
infrastructure configuration is matched and the confidence interval excludes
zero.

If a proprietary product cannot expose or match model/effort/sampling settings,
classify it under the product axis and say so. Do not silently attribute its
result to harness engineering.

## Metrics and reporting

Track more than task completion:

| Metric | What it measures |
| --- | --- |
| Task success rate | Correctness |
| Wall-clock execution time | End-to-end speed |
| Tool-call latency | Execution overhead |
| Token consumption (input/output/cache) | Context and cost efficiency |
| Peak memory usage | Resource efficiency |
| Recovery rate | Resilience to failures |
| Cost per successful task | Economic efficiency |
| Failure taxonomy | Where and why the harness loses |

Report separate rankings for accuracy, execution time, cost per successful
task, token efficiency, reliability, and harness overhead. Use a Pareto frontier
to show trade-offs instead of collapsing them into one composite score.

Every report states which differences are harness-caused, model-caused, or
infrastructure-caused. Include per-task results, confidence intervals, token
counts, cost, failure taxonomy, and the environment fingerprint. Ship
representative trajectories where they are safe to share.

Store the report under `docs/benchmarks/<date>-<slug>/` (or `docs/research/`
when it is primarily an investigation), with the job config and pinned versions.
Link concrete BUG/FEAT findings to their own cards; do not expand the benchmark
card into a product-fix card.

## Workload sizing

Compute the workload from the actual compatible arms:

```text
total trials = harnesses x models x tasks x attempts
cost = trials x (input tokens x input price + output tokens x output price)
       + infrastructure cost
```

Use pilot variance to size the comparison; do not assume a fixed number of
trials. The agent-benchmarks methodology gives a two-sample planning rule:
`n ~= 16 sigma^2 / delta^2` per arm for 80% power and 95% confidence, with
`delta` the minimum detectable effect of practical interest. High-skew metrics
need more samples.

The illustrative "8 harnesses x 2 models x 30 tasks x 3 attempts = 1,440
evaluations" is a sizing example, not a budget commitment. Recompute with
current prices, actual model-harness compatibility, and the measured variance.

## First milestone

1. Integrate ORT into Harbor and pass `hello-world`.
2. Pick one model version supported across the selected harnesses.
3. Run five harnesses (ORT, vanilla `opencode`, Codex CLI, Claude Code,
   Terminus 2; Mini-SWE-Agent optional) on 30 representative Terminal-Bench
   tasks with 3 attempts each in identical sandboxes.
4. Repeat one infrastructure slice at 1x / 3x / uncapped resources for ORT.
5. Publish a report with success, cost, latency, tokens, memory, recovery, and
   Pareto trade-offs, with explicit attribution.
6. Expand to a second model, a second benchmark, or a second domain only after
   the first comparison is reproducible.

## Open questions

- Which model/provider gives the broadest stable harness support for the first
  slice?
- Can ORT install offline in the task image with its native provider bundle, or
  must the first adapter download a pinned release?
- Which ORT capabilities belong to the product under test versus isolation mode?
- How should proprietary products be compared when effort and sampling cannot
  be matched?
- What is the smallest task slice with enough statistical power?
- Does OS/kernel/filesystem choice move scores after resource enforcement is
  controlled?
- How do ORT task packs and run records stay shared with `agent-benchmarks`
  without duplicating ownership?
- Should the ORT Harbor adapter live in this repo or in `agent-benchmarks`?

## Sources

- Terminal-Bench 2.0: [arXiv:2601.11868](https://arxiv.org/abs/2601.11868),
  Table 2 and Section 3; 89 tasks, Harbor runner.
- Harness-Bench: [arXiv:2605.27922](https://arxiv.org/abs/2605.27922); 106
  tasks, 5,194 trajectories.
- Anthropic, "Infrastructure noise in agentic coding evals", 2026-02-05:
  <https://www.anthropic.com/research/infrastructure-noise>.
- Harbor documentation: <https://docs.harborframework.com/> (pre-integrated
  agents, custom agents, run a job, quick start).
- Terminal-Bench leaderboard: <https://www.tbench.ai/>.
- Cross-repo policy: `~/standards/docs/evaluation-conventions.md`.
- Benchmark program and methodology: `~/apps/agent-benchmarks` (`PROGRAM-001`,
  `knowledge/benchmark-methodology.md`).

## Provenance

Created 2026-12-24 from an operator request in an ORT session. External claims
were checked against the primary sources above on 2026-12-24. Corrections from
the initial draft:

- Anthropic's study varies resource enforcement and provisioning, not the OS
  brand; OS performance remains a variable to measure.
- The three comparison axes are benchmark arms, not evaluation tracks under the
  cross-repo evaluation conventions.
- The 1,440-trial / $720 example is illustrative sizing, not a budget.
