---
id: "BUG-144"
title: "Do not probe or register remote Ollama providers (mb1/OIZG) until Ollama is the active provider"
priority: "P1"
type: "bug"
area: "BUG"
spec: "invariants/runtime-lifecycle.md"
status: "todo"
created: "2026-12-26"
updated: "2026-12-26"
---

# Do not probe or register remote Ollama providers (mb1/OIZG) until Ollama is the active provider

## Summary

The startup TTI work (`PERF-001`, `BUG-143`, `PERF-002`) removed blocking waits
from the first-prompt path, but normal ORT startup can still issue remote
Ollama/provider requests (notably configured `mb1`/`OIZG` endpoints) even when
the active model is a cloud model such as `opencode-go/iceman-contributor-free`.

Owner direction (2026-12-26): do not request OIZG or mb1 as providers until
those providers/models are actually launched/selected (for example through
`orti`/`ortii` or an explicit `ollama/...` model/provider selection). Treating
remote Ollama as opt-in/lazy is the simplest correct fix.

Parent program: `BUG-139`. Related follow-up: standards-side `STD-253`.

## Evidence

- `crates/opencode-cli/src/main.rs:843`: for `Run`/`Serve`/`Web`/`Acp`, a
  background `ollama::probe()` is spawned whenever
  `ollama.explicitly_configured()` is true. The TUI launcher spawns a `serve`
  child, so the server process still runs this probe at startup.
- `crates/opencode-provider/src/ollama.rs:109`: `explicitly_configured()` is
  true when a host OR model was configured
  (`OLLAMA_REMOTE_HOST`/`OLLAMA_REMOTE_MODEL`, `ollama.json`, `OLLAMA_HOST`).
  It does not check whether the effective provider/model is Ollama.
- `crates/opencode-provider/src/ollama.rs:299`: probe sends
  `GET <base_url>/models` and then `GET <host>/api/tags` with a 3 s timeout.
- `BUG-098` records an observed configured endpoint
  `http://matrillobase1.tail35841.ts.net:11436/v1` being probed on non-Ollama
  runs and emitting the failure diagnostic.
- Current operator env: `~/.config/opencode/ollama.json` has a configured model
  (`inkling-2-mini:latest`), and standards exports OIZG/mb1 Ollama base URLs;
  `ortii` overlay points at `oizg-rem-034.lan:8089`. `PERF-001` isolated the
  harness HOME/XDG, so remote Ollama polling was not part of the measured TTI
  cell even though real launches may still make those requests.
- `BUG-143`/`PERF-002` made these requests non-blocking for TTI but did not
  stop them; the owner identifies OIZG/mb1 querying as the remaining
  startup/traffic problem.

## Required changes

- Gate both provider probing and remote Ollama provider activation/registration
  on the effective provider/model being `ollama` (explicit `--model ollama/...`,
  `orti`/`ortii` overlay, workspace/provider selection, or explicit provider
  use). A cloud-model `ort` launch must not probe a configured remote Ollama
  host.
- Treat configured remote Ollama endpoints as lazy: do not advertise/register
  their models as active/default until Ollama is selected/used, or lazily
  discover/refresh on provider selection/use. Keep explicit local model alias
  behavior (`orti`/`ortii` `OPENCODE_CONFIG` overlays) intact.
- Preserve explicit `ollama/...` diagnostics in logs/debug output (and fix the
  non-Ollama diagnostic noise in `BUG-098`) without blocking the prompt.
- Do not hardcode mb1/OIZG hostnames or endpoints in ORT; host/transport policy
  stays in standards. Do not add a second health/readiness timeout.
- Add a bounded request/probe test proving a default non-Ollama run with an
  unreachable configured remote Ollama host performs no HTTP requests and emits
  no Ollama failure diagnostic, while an explicit `ollama/...` run still probes
  and reports correctly.

## Acceptance criteria

- [ ] Default `ort` (cloud model) with a configured unreachable mb1/OIZG/Ollama
      endpoint makes zero requests to that endpoint and prints no Ollama
      diagnostic.
- [ ] Explicit `--model ollama/<tag>` (including `orti`/`ortii` overlays) still
      connects/probes as needed and keeps clear diagnostics on failure.
- [ ] Provider list/selection remains truthful; lazy registration does not break
      provider picker, model limits, or resume/session model restoration.
- [ ] Automated test covers the no-request non-Ollama path and explicit-Ollama
      path.
- [ ] TTI harness remains within budget and requests are attributable in logs.

## Non-goals

- Standards launcher discovery changes (owned by `STD-253`; do not edit
  `~/standards` from this repo).
- Changing endpoint/tunnel topology (`INFRA-164`) or llama.cpp/Ollama serving.
- Prompt/model changes after Ollama is explicitly selected.

## Related items

- `BUG-098` Ollama probe noise on non-Ollama runs.
- `BUG-090` synchronous remote-Ollama startup probe (done).
- `BUG-139` startup TTI umbrella (`refinement`).
- `BUG-143` prompt-first startup (`qa`).
- `PERF-001` TTI instrumentation/harness (`qa`).
- `PERF-002` background periodic aux refresh (`qa`).
- `STD-253` standards launcher `orti`/`ortii` lazy endpoint discovery.
- `H-037` startup TTI handoff (completed implementation).
- `H-038` follow-up handoff covering this card + `STD-253`.

## Disposition

Open — owner direction 2026-12-26; cards only, no implementation yet.
