# Formal Specifications

Canonical location for TLA+/PlusCal specs, model-checker configs, and TLC output,
per the standards TLA+ workflow.

## Queued message state machine

- `QueuedMessageState.tla` — per-session prompt-queue state machine (current
  implementation vs. corrected ownership/recovery model, plus the proposed
  end-of-run auto-sweep alternative).
- `QueuedMessageState.current.cfg` — models today's server behavior (fails).
- `QueuedMessageState.current-abort.cfg` — isolates the abort orphaning path.
- `QueuedMessageState.current-restart.cfg` — isolates the restart orphaning path.
- `QueuedMessageState.current-idle.cfg` — settled session keeps a queued marker.
- `QueuedMessageState.current-status.cfg` — cancel leaves `status = queued`.
- `QueuedMessageState.fixed.cfg` — corrected design (safety + liveness pass).
- `QueuedMessageState.fixed4.cfg` — 4-prompt stress variant of the corrected design.
- `QueuedMessageState.sweep-orphan.cfg` — current behavior **plus** an end-of-run
  auto-sweep: `QueuedOwned` is still violated (the sweep reacts after the orphan).
- `QueuedMessageState.sweep-rerun.cfg` — the auto-sweep re-admits an aborted prompt,
  violating `AbortedNotRequeued` (auto-executes work the user cancelled).
- `QueuedMessageState.fixed-sweep.cfg` — corrected design with the sweep enabled; the
  sweep never fires, so it is redundant once ownership is authoritative.
- `QueuedMessageState.*.tlc.out` — raw TLC output for each config.
- `queued-message-notes.md` — state-space inventory, cited transitions, invariants,
  TLC results, the auto-sweep study, and the code gaps the model reproduces.

Run through the standards entry point (`tla-sany`, `tla-tlc`) or the pinned
`tla2tools.jar` directly:

```bash
cd proofs
# parse
tla-sany QueuedMessageState.tla

# current implementation: expected invariant violation
tla-tlc QueuedMessageState -config QueuedMessageState.current-abort.cfg

# end-of-run auto-sweep: expected violations (not a fix)
tla-tlc QueuedMessageState -config QueuedMessageState.sweep-orphan.cfg
tla-tlc QueuedMessageState -config QueuedMessageState.sweep-rerun.cfg

# corrected design: expected pass
tla-tlc QueuedMessageState -config QueuedMessageState.fixed.cfg
```

Deadlock checking is irrelevant for the finite bounded model; the committed runs use
`-deadlock`.
