# Wiki Index

The wiki contains architecture direction, version planning, and product-boundary documents for `scopemux-code`.

## Document roles

- `wiki/` explains intent, scope, version gates, and roadmap direction.
- `invariants/` contains normative final-system truths.
- `docs/` contains implementation and behavior documentation for the current codebase.
- `boards/` tracks work items, deferred items, and future product triage.

## Navigation

- `vision.md` defines the product intent and near-term posture.
- `product-boundary.md` defines what this product is and is not.
- `reference-strategy.md` explains how the TypeScript repo is used as a reference line.
- `agent-evaluation-strategy.md` defines how the Rust runtime is judged across V1 through V3.
- `scopemux-integration-plan.md` defines the deferred retrieval boundary, how `scopemux-core` can help this project, and the guardrails for integrating it.
- `scopemux-map-integration.md` defines the idealized `scopemux` map model: current/target state, delta views, observability and refactor nodes, incremental reconciliation, and the runtime integration phases.
- `laya-integration.md` defines what `laya` is, its candidate integration surfaces (MCP tools or a decision-provider boundary), and the guardrails that keep runtime authority intact.
- `jev-ultrafast-integration.md` defines what Jev UltraFast is, records that it is not planned for integration, and scopes the boundary and guardrails that would apply if a browser-automation capability were ever adopted.
- `jev-10-levels.md` breaks down the "10 Levels of Jev" talk about using a cheap, JSON-programmable decision model inside an agent harness, folds in the companion "Self-Compact Pi Agent" harness for Level 7, and maps those patterns to candidate `scopemux-code` surfaces as a reference only.
- `indydevdan-videos.md` indexes the IndyDevDan YouTube catalog (latest 30 uploads separated from the earlier archive) as a transcript-sourcing aid, with prioritized acquisition recommendations tied to V1 workflow surfaces and open questions.
- `ai-engineer-videos.md` indexes and categorizes the AI Engineer YouTube channel (1199 talks), with a focused research section on ontologies and the semantic layer.
- `agent-debugging-without-tui.md` defines the preferred non-TUI QA/debug path for agent-session runtime work.
- `cli-surface.md` is the canonical reference for CLI task-surface and TUI launch/detach/attach behavior, and maps the owning `CLI-*` board items.
- `advanced-coding-session-polling.md` defines the low-context waits on coding-session state, including the agreed first agent-tool slice and its follow-up cards.
- `coding-session-parity-audit.md` audits the Rust coding-session agentic path against the reference behavior (`BUG-004` evidence).
- `agent-modes-and-custom-agents.md` defines the agent/mode model, builtin agents, default resolution, custom-agent config, permission rulesets, and the disabled `general` builtin.
- `provider-side-visibility.md` inventories what a coding-session provider receives, classifies it by sensitivity, and documents exposure-limiting controls and per-provider payload differences.
- `v1.md` defines the first serious personal daily-driver target.
- `v1-runtime-loop.md` defines the concrete bounded-task execution model for V1.
- `v2.md` defines the next reliability and retrieval step.
- `v3.md` defines broader daily-use coverage.
- `future-versions.md` captures later capability areas and deferred surfaces.

## Normative boundary

- The wiki is planning and architecture guidance.
- Invariants are the authoritative project truths for the final desired system.
- Reference by path, not by inheritance: files in `$HOME/repos/opencode-modded` may inform this repo, but they do not become policy unless adopted here.
