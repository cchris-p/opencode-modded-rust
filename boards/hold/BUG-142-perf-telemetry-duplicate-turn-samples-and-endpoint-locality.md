---
id: "BUG-142"
title: "Perf telemetry emits near-duplicate turn samples and labels remote Ollama endpoints as local"
priority: "P1"
type: "bug"
area: "BUG"
spec: "wiki/agent-evaluation-strategy.md"
status: "hold"
created: "2026-12-24"
updated: "2026-12-24"
attention: "Blocked by BUG-140 display gate; promote and implement only after the chat display lands"
---

# Perf telemetry emits near-duplicate turn samples and labels remote Ollama endpoints as local

## Summary

Two data-integrity defects distort the telemetry used to evaluate ScopeMux:

1. **Near-duplicate turn samples.** Some turns are written twice with the same
   `session_id` and `created_at`; the pairs differ only in best-effort GPU
   fields (one has `gpu_*` values, the other has `null`). Aggregates that count
   rows overstate turn counts and can double-count retrieval metrics.
2. **Wrong endpoint locality.** On matrillobase1 the Qwen provider is `ollama`
   with `baseURL = http://oizg-rem-034:8089/v1`, a remote host, but the perf
   sample records `endpoint_kind = "local"`. The `local`/`hosted` tag is being
   derived from the provider id rather than the resolved endpoint, so a remote
   Ollama/llama.cpp host is mislabeled.

## Evidence (2026-12-24)

- matrillobase1 `samples.jsonl`: **39 extra turn rows out of 439** (439 rows,
  400 unique `(session_id, created_at)`); Jasper: **19 extra out of 370** (370
  rows, 351 unique).
- For `ses_4df429c47470444b964229b67a6e6c8e` there are two rows with
  `created_at=1797824725732` and identical turn/retrieval values; the only
  differences are `gpu_util_pct`, `gpu_vram_total_mb`, and `gpu_vram_used_mb`.
- matrillobase1 `~/.config/opencode/ort-qwen4.config.json` points the `ollama`
  provider at `http://oizg-rem-034:8089/v1`; the emitted samples still say
  `endpoint_kind=local` and `target_endpoint_host=null`.
- The `software-analysis` analysis had to deduplicate by
  `(session_id, created_at)` manually; a naive read would have doubled the
  apparent retrieval-turn count (18 rows became 9 unique turns).

## Scope

### 1. One turn, one sample

- Identify why a completed turn produces two samples (multiple writers, a
  retry/finalization path, or the best-effort GPU probe racing the drop guard)
  and emit exactly one authoritative sample per turn.
- If the GPU probe is asynchronous, update the one sample or attach the GPU
  fields to the same record instead of writing a second record.
- Deduplicate defensively in the read/query surface (`debug perf` and archive
  ingest) by a stable turn key if old data must remain queryable.
- Add tests that assert one `turn` sample per completed/aborted turn with the
  same `session_id`/`created_at`.

### 2. Endpoint locality

- Derive `endpoint_kind` from the resolved provider endpoint (`baseURL` host),
  not just the provider id.
- Record `target_endpoint_host` for remote/local endpoints where resolvable;
  use `local` only when the endpoint is actually the caller host (or a
  loopback address).
- Keep the `provider_id`/`model_id` tags unchanged.
- Add tests for: loopback => `local`; tailnet/LAN host => remote; hosted
  provider => `hosted`; unknown endpoint => explicit unknown rather than a
  default `local`.

### 3. Documentation

- Update the sample contract in `wiki/agent-evaluation-strategy.md` to state the
  one-sample-per-turn invariant and the endpoint-classification rule.
- Note the dedupe key for historical data in the local/archive query docs.

## Execution policy (owner, 2026-12-24)

- Implement in a dedicated temporary worktree; one card = one branch = one PR
  targeting `development`.
- Merge the PR to `development` after local verification; QA runs on the merged
  `development` build.
- After merge, leave this card in `qa` (not `done`) for later owner testing.
- Remove the worktree and merged branch before finishing; never merge to `main`.

## Non-goals

- Adding new retrieval-quality or outcome fields (`SCOPE-029`).
- Changing the perf store path, schema version, or retention.
- Changing retrieval behavior, budgets, or activation.
- Rewriting historical rows; the read surface may dedupe them instead.

## Acceptance criteria

- [ ] A completed or aborted turn emits exactly one `turn` sample.
- [ ] Tests fail if two samples with the same turn key are emitted for one turn.
- [ ] `debug perf` and the archive read surface dedupe historical rows by a
      stable turn key (or the card records the chosen invariant).
- [ ] `endpoint_kind` and `target_endpoint_host` reflect the resolved base URL;
      matrillobase1's Qwen-via-OIZG endpoint is not reported as `local`.
- [ ] Hosted endpoints remain `hosted`; loopback remains `local`.
- [ ] The sample-contract docs state both invariants.
- [ ] Existing telemetry tests remain green.

## Verification

- Fresh Qwen turn on matrillobase1: `debug perf --session <id>` reports one
  sample for the turn; `endpoint_kind` is remote and `target_endpoint_host`
  identifies the OIZG host.
- Local loopback endpoint fixture: `endpoint_kind=local`.
- Re-run the `software-analysis` dedupe count: raw rows equal unique turn keys
  on a new build.
- `cargo test -p opencode-util --lib perf`, `cargo test -p opencode-session
  --lib perf`, and the relevant server/CLI tests.

## Related

- `BUG-140` — display gate
- `BUG-141` — candidate dedupe (separate from sample dedupe)
- `SCOPE-028` — relevance/activation
- `SCOPE-029` — measurement joins that depend on trustworthy turn counts
- `FUTURE-PROOFING-018` — telemetry emitter
- `FEAT-102` — runtime/history/memory telemetry
- `SCOPE-023` / `SCOPE-026` — retrieval dimensions and local query surface
- `STD-199` / `STD-246` — archive ingest/query (external)
- `SCOPE-027` — analysis that had to dedupe manually
- `H-036` — handoff sequencing
