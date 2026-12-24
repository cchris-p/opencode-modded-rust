# Per-Host ORT Active Session Limits (Evidence Note)

_Generated 2026-12-24 from `FEAT-106`._

Policy lives in `~/standards/opencode/host-limits.json`
(`~/standards/docs/agent-session-cap.md`): every registered host currently uses
soft **3** / ceiling **4** agent sessions counted across vanilla + ORT, with a
per-session memory cap (`session_memory_max_mb=8192`) only on `matrillobase1`.
This note records the telemetry evidence for whether any host should change its
active-session limit. It does not edit the policy.

## Question

Which machine should set its max ORT active session limit, and to what?

## Data and method

- Source: `record_type = "runtime"` performance samples (15s cadence) from the
  central session archive on CaveHouse
  (`/volume1/temp-storage-volume-1/opencode-sessions/ort/<host>/*/perf.jsonl`,
  non-overlapping snapshots) and the local OIZG store
  (`~/Library/Application Support/opencode/perf/samples.jsonl`). Hosts covered
  include `j8rsxy`, `jasper`, `matrillobase1`, `matrillosub1`, `oizg-rem-034`,
  `webapps`, `xp-farmer`; archive ranges span 2026-12-17 through 2026-12-23.
- Local reproduction:
  `opencode-modded-rust debug perf --path <store> --record-type runtime --format summary`
  (add `--hostname <host>` to scope to one host). The archive-side probe used the
  same runtime fields, grouped by the archive's per-host system directory.
- Memory is **process-level** (`server_rss_mb`, `plugin_child_rss_mb`; total
  tree RSS = server + plugin children). ORT does not track per-session RSS inside
  a shared server process. The honest signal is process RSS as a function of
  `active_session_count` at sample time.
- Host RAM totals were read read-only via `ssh` (`/proc/meminfo` or
  `sysctl hw.memsize`) for context. `xp-farmer` and `matrillosub2` were not
  reachable at collection time.

## Observed data (MB unless noted)

| host | runtime samples | active max | active 0 / 1 / 2 / unk | server RSS p50 / p95 / max | total RSS p50 / p95 / max | host RAM MiB | total p95 % RAM |
| --- | ---: | ---: | --- | --- | --- | ---: | ---: |
| `matrillobase1` | 43,883 | 1 | 31,421 / 12,450 / 0 / 12 | 344 / 742 / 7280 | 611 / 1021 / 7500 | 32,089 | 3.2% |
| `matrillosub1` | 32,299 | 2 | 24,852 / 7,442 / 1 / 4 | 400 / 2337 / 2459 | 988 / 2719 / 2891 | 22,364 | 12.2% |
| `webapps` | 29,113 | 2 | 21,274 / 7,823 / 11 / 5 | 396 / 817 / 894 | 643 / 1106 / 1255 | 15,989 | 6.9% |
| `jasper` | 12,456 | 2 | 7,657 / 4,787 / 9 / 3 | 290 / 414 / 553 | 781 / 1271 / 1366 | 64,246 | 2.0% |
| `j8rsxy` | 27,781 | 1 | 18,674 / 9,106 / 0 / 1 | 100 / 132 / 159 | 232 / 340 / 402 | 16,384 | 2.1% |
| `oizg-rem-034` | 37,029 | 2 | 27,392 / 9,631 / 1 / 5 | 51 / 105 / 145 | 186 / 273 / 436 | 49,152 | 0.6% |
| `xp-farmer` | 2,368 | 1 | 1,286 / 1,080 / 0 / 2 | 161 / 280 / 297 | 674 / 911 / 932 | n/a | n/a |

Totals: **184,929** runtime samples. `active_session_count` was 0 in 71.7% and 1
in 28.3% of samples; **22 samples** showed 2 active sessions and **zero samples**
showed 3 or more.

## Findings

1. **No host needs a lower active-session limit on this evidence.** At the
   observed concurrency (0-2 active sessions) the highest total-tree RSS p95 is
   2,719 MB (`matrillosub1`, 12.2% of its RAM); every other host is below 1,300 MB
   p95 and below 7% of RAM. No `cap_breach` event was recorded on any host.
2. **Memory peaks are not driven by active session count.** The largest
   observed sample (`matrillobase1` 7,280 MB server RSS, 7,500 MB total) happened
   with 0 active sessions, while the four hosts with 2-active samples were at
   modest RSS in those samples. Lowering the active-session cap would not prevent
   the memory outlier.
3. **No host should be raised above 3/4 yet.** Three or more concurrent active
   sessions were never captured; 15s sampling can miss short overlaps, so the
   data cannot justify a higher ceiling either.
4. **`matrillobase1` is the only host near a configured bound.** It is the only
   host with `session_memory_max_mb=8192`, and its 7,500 MB peak total-tree RSS is
   ~92% of that cap (0 breaches). Keep the cap and 3/4; treat its RSS outlier as
   the item to watch.
5. **`matrillosub1` memory is baseline, not concurrency.** Its p95 total RSS at
   active=0 (2,785 MB) is higher than at active=1 (2,586 MB), so its footprint is
   not explained by active-session concurrency.

## Recommendation

- **Keep the fleet uniform soft 3 / ceiling 4** for every host above; do not
  lower `max_agent_sessions` on any host from this evidence, and do not raise it.
- **Keep `matrillobase1` `session_memory_max_mb=8192`** and monitor its
  ~7.3-7.5 GB RSS outlier; it is the only host where a configured memory bound is
  within ~10%.
- Optionally, as a separate standards policy decision, consider a generous
  per-session memory bound on the other hosts (they currently have none) as a
  guardrail against process-level outliers unrelated to concurrency, not as a
  concurrency limit.
- Re-run this analysis with `opencode-modded-rust debug perf --record-type runtime`
  after a period that captures 3+ concurrent ORT sessions before revisiting
  either direction.

## Caveats

- `active_session_count` counts ORT server-side active prompt sessions only; the
  fleet cap counts vanilla + ORT together.
- 15s sampler cadence can miss short-lived overlapping sessions, and runtime
  samples are process-level, not per-session RSS.
- `j8rsxy` and `oizg-rem-034` archived records carry `hostname = "unknown"` from
  before the `hostname()` fallback fix; the analysis grouped them via the archive
  system directory. Future records use the OS host name on Unix.
- `xp-farmer` and `matrillosub2` RAM totals were not read; `panda-express` had no
  archived perf file at collection time.
