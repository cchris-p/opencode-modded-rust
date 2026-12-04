------------------------- MODULE QueuedMessageState -------------------------
\* Model of the per-session prompt queue and the lifecycle of the
\* `queued_pending` marker that drives the TUI "QUEUED / will be considered"
\* footer. See proofs/queued-message-notes.md for the cited Rust inventory.
\*
\* Two models are selectable with the constant `Mode`:
\*   "current" - today's server behavior: the marker is cleared only deep inside
\*               the run, after context resolution; queue ownership is volatile.
\*   "fixed"   - corrected design: the marker clears atomically when ownership
\*               moves from the waiting queue to the active runner, and startup
\*               reconciles persisted markers instead of orphaning them.
\*
\* An independent switch `EnableAutoSweep` models the proposed end-of-run "final
\* processing" that re-admits orphaned queued messages and runs them again. It is
\* studied as an alternative to the ownership fix: see `AutoSweep` and
\* `AbortedNotRequeued` below, and the results in proofs/queued-message-notes.md.
\*
\* The model intentionally abstracts rendering, providers, and streaming. It
\* models ownership and marker lifetime only: that is where the state machine
\* violation lives.

EXTENDS Naturals, Sequences

CONSTANTS Prompts, NoOwner, QueueLimit, Mode, EnableAbort, EnableRestart,
          EnableAutoSweep

ASSUME NoOwner \notin Prompts
ASSUME Prompts # {}
ASSUME QueueLimit \in Nat /\ QueueLimit > 0
ASSUME Mode \in {"current", "fixed"}
ASSUME EnableAbort \in BOOLEAN
ASSUME EnableRestart \in BOOLEAN
ASSUME EnableAutoSweep \in BOOLEAN

MessageStates ==
  {"none", "queued", "active", "finished", "cancelled", "unstarted"}

\* Remove the first occurrence of `x` from sequence `s` (queue entries unique).
RECURSIVE Remove(_, _)
Remove(s, x) ==
  IF Len(s) = 0 THEN <<>>
  ELSE IF Head(s) = x THEN Tail(s)
  ELSE <<Head(s)>> \o Remove(Tail(s), x)

VARIABLES
    msg,       \* msg[p]: per-user-message marker lifecycle
    queue,     \* waiting prompts in admission (FIFO) order; volatile
    owner,     \* prompt popped out of queue and owned by the active runner
    phase,     \* owner phase: idle | resolving | running
    draining,  \* a drain loop owns the session
    status,    \* exposed SessionRunStatus: idle | busy | queued
    admitted,  \* monotonic acceptance order
    aborted    \* prompts the user explicitly aborted (bounded set)

vars == <<msg, queue, owner, phase, draining, status, admitted, aborted>>

Init ==
  /\ msg      = [p \in Prompts |-> "none"]
  /\ queue    = <<>>
  /\ owner    = NoOwner
  /\ phase    = "idle"
  /\ draining = FALSE
  /\ status   = "idle"
  /\ admitted = <<>>
  /\ aborted  = {}

(* --------------------------------------------------------------------- *)
(* Accept: materialize the user message with `queued_pending` and append  *)
(* it to the FIFO queue. (routes.rs:2926-2965)                            *)
(* --------------------------------------------------------------------- *)
Accept(p) ==
  /\ p \in Prompts
  /\ msg[p] = "none"
  /\ Len(queue) < QueueLimit
  /\ msg'      = [msg EXCEPT ![p] = "queued"]
  /\ queue'    = Append(queue, p)
  /\ admitted' = Append(admitted, p)
  /\ aborted'  = aborted
  /\ IF ~draining
       THEN draining' = TRUE /\ status' = "busy"
       ELSE draining' = draining /\ status' = "queued"
  /\ UNCHANGED <<owner, phase>>

(* --------------------------------------------------------------------- *)
(* Pop: drain takes the head out of the queue and owns it. The waiting    *)
(* count drops and the run begins resolving. (routes.rs:3086-3110)        *)
(* --------------------------------------------------------------------- *)
Pop ==
  /\ draining
  /\ owner = NoOwner
  /\ Len(queue) > 0
  /\ LET p == Head(queue) IN
       /\ owner' = p
       /\ queue' = Tail(queue)
       /\ msg'   = IF Mode = "fixed"
                     THEN [msg EXCEPT ![p] = "active"]
                     ELSE msg
  /\ phase'  = "resolving"
  /\ status' = "busy"
  /\ UNCHANGED <<draining, admitted, aborted>>

(* --------------------------------------------------------------------- *)
(* Consume: the runner reuses the materialized message and clears the     *)
(* marker. (prompt.rs:410-421) In current mode this is the only clear.    *)
(* --------------------------------------------------------------------- *)
Consume ==
  /\ owner # NoOwner
  /\ phase = "resolving"
  /\ msg'   = [msg EXCEPT ![owner] = "active"]
  /\ phase' = "running"
  /\ UNCHANGED <<queue, owner, draining, status, admitted, aborted>>

(* --------------------------------------------------------------------- *)
(* Finish: turn completes, owner released, drain continues or settles.    *)
(* --------------------------------------------------------------------- *)
Finish ==
  /\ owner # NoOwner
  /\ phase = "running"
  /\ msg'   = [msg EXCEPT ![owner] = "finished"]
  /\ owner' = NoOwner
  /\ phase' = "idle"
  /\ IF Len(queue) = 0
       THEN draining' = FALSE /\ status' = "idle"
       ELSE draining' = TRUE  /\ status' = "queued"
  /\ UNCHANGED <<queue, admitted, aborted>>

(* --------------------------------------------------------------------- *)
(* Abort / panic / timeout / early return: ownership is dropped without   *)
(* necessarily reaching Consume. (routes.rs:4930-4974, 3086-3160,         *)
(* 4263-4288)                                                             *)
(* --------------------------------------------------------------------- *)
Abort ==
  /\ EnableAbort
  /\ owner # NoOwner
  /\ msg'     = IF Mode = "fixed"
                  THEN [msg EXCEPT ![owner] = "cancelled"]
                  ELSE msg
  /\ aborted' = aborted \union {owner}
  /\ owner'   = NoOwner
  /\ phase'   = "idle"
  /\ IF Len(queue) = 0
       THEN draining' = FALSE /\ status' = "idle"
       ELSE draining' = TRUE  /\ status' = "queued"
  /\ UNCHANGED <<queue, admitted>>

(* --------------------------------------------------------------------- *)
(* Explicit cancel of a waiting prompt. (routes.rs:4981-5028)             *)
(* --------------------------------------------------------------------- *)
Cancel(p) ==
  /\ p \in Prompts
  /\ \E i \in 1..Len(queue): queue[i] = p
  /\ queue' = Remove(queue, p)
  /\ msg'   = [msg EXCEPT ![p] = "cancelled"]
  /\ IF Mode = "current"
       THEN UNCHANGED <<draining, status>>
       ELSE IF Len(Remove(queue, p)) = 0
              THEN IF owner = NoOwner
                     THEN draining' = FALSE /\ status' = "idle"
                     ELSE draining' = draining /\ status' = "busy"
              ELSE draining' = draining /\ status' = "queued"
  /\ UNCHANGED <<owner, phase, admitted, aborted>>

(* --------------------------------------------------------------------- *)
(* DrainIdle: the drain loop observes an empty queue and settles. This is  *)
(* the `pop_front -> None` branch that sets `queue.active = false` and     *)
(* SessionRunStatus::Idle. (routes.rs:3090-3102)                           *)
(* --------------------------------------------------------------------- *)
DrainIdle ==
  /\ draining
  /\ owner = NoOwner
  /\ Len(queue) = 0
  /\ draining' = FALSE
  /\ status'   = "idle"
  /\ UNCHANGED <<msg, queue, owner, phase, admitted, aborted>>

(* --------------------------------------------------------------------- *)
(* Restart: the in-memory queue is lost. Persisted session messages keep  *)
(* their metadata, including `queued_pending`. (routes.rs:418-428; the    *)
(* storage load path has no reconciliation - see notes.)                  *)
(* --------------------------------------------------------------------- *)
Restart ==
  /\ EnableRestart
  /\ queue'    = <<>>
  /\ owner'    = NoOwner
  /\ phase'    = "idle"
  /\ draining' = FALSE
  /\ status'   = "idle"
  /\ msg'      = IF Mode = "fixed"
                    THEN [p \in Prompts |->
                            IF msg[p] = "queued" THEN "unstarted" ELSE msg[p]]
                    ELSE msg
  /\ UNCHANGED <<admitted, aborted>>

(* --------------------------------------------------------------------- *)
(* AutoSweep: the proposed "final processing at the end" that notices a   *)
(* message still marked queued with no queue entry and no owner, and      *)
(* re-admits it so a runner will ingest (re-execute) it.                   *)
(*                                                                        *)
(* Enabled only when EnableAutoSweep is TRUE. Studied because the owner    *)
(* asked whether this could be the only fix needed. It does not prevent    *)
(* the orphan state itself (the marker is still wrong before the sweep),   *)
(* and it re-runs prompts the user already aborted (`AbortedNotRequeued`). *)
(* --------------------------------------------------------------------- *)
AutoSweep ==
  /\ EnableAutoSweep
  /\ owner = NoOwner
  /\ phase = "idle"
  /\ \E p \in Prompts:
       msg[p] = "queued"
       /\ ~(\E i \in 1..Len(queue): queue[i] = p)
  /\ LET p == CHOOSE p \in Prompts:
                     msg[p] = "queued"
                     /\ ~(\E i \in 1..Len(queue): queue[i] = p)
     IN /\ queue'     = Append(queue, p)
        /\ draining'  = TRUE
        /\ status'    = "busy"
        /\ UNCHANGED <<msg, owner, phase, admitted, aborted>>

Next ==
  \/ \E p \in Prompts: Accept(p)
  \/ Pop
  \/ Consume
  \/ Finish
  \/ DrainIdle
  \/ Abort
  \/ \E p \in Prompts: Cancel(p)
  \/ Restart
  \/ AutoSweep

Spec == Init /\ [][Next]_vars
FairSpec == Spec /\ WF_vars(Next)

(* --------------------------------------------------------------------- *)
(* Derived state predicates                                                *)
(* --------------------------------------------------------------------- *)
PersistedQueued(p) == msg[p] = "queued"
InQueue(p) == \E i \in 1..Len(queue): queue[i] = p
WasAborted(p) == p \in aborted
WasAdmitted(p) == \E i \in 1..Len(admitted): admitted[i] = p
PositionOf(s, p) == CHOOSE i \in 1..Len(s): s[i] = p

TypeOK ==
  /\ msg \in [Prompts -> MessageStates]
  /\ queue \in Seq(Prompts)
  /\ owner \in (Prompts \union {NoOwner})
  /\ phase \in {"idle", "resolving", "running"}
  /\ draining \in BOOLEAN
  /\ status \in {"idle", "busy", "queued"}
  /\ admitted \in Seq(Prompts)
  /\ aborted \in SUBSET Prompts

(* THE core invariant: a message that still advertises "will be considered"
   must have an owner. It is either waiting in the queue or held by the
   active runner. No third state may exist. *)
QueuedOwned ==
  \A p \in Prompts: PersistedQueued(p) => (InQueue(p) \/ owner = p)

(* A settled session cannot leave a queued footer behind forever. *)
IdleNoQueued ==
  status = "idle" => \A p \in Prompts: ~PersistedQueued(p)

(* Queue structure: unique, all marked queued, all admitted. *)
QueueSane ==
  /\ \A i, j \in 1..Len(queue): i # j => queue[i] # queue[j]
  /\ \A i \in 1..Len(queue): msg[queue[i]] = "queued"
  /\ \A i \in 1..Len(queue): WasAdmitted(queue[i])

(* FIFO by acceptance order. *)
Fifo ==
  \A i, j \in 1..Len(queue):
    i < j => PositionOf(admitted, queue[i]) < PositionOf(admitted, queue[j])

(* Run-status and ownership agree. *)
OwnerSane ==
  /\ (owner = NoOwner) <=> (phase = "idle")
  /\ (owner # NoOwner) => WasAdmitted(owner)

StatusSane ==
  /\ (status = "idle") <=> (~draining /\ owner = NoOwner /\ Len(queue) = 0)
  /\ (status = "queued") => Len(queue) > 0

(* Explicitly cancelled prompts are not still waiting. *)
CancelRemoved ==
  \A p \in Prompts: msg[p] = "cancelled" => ~InQueue(p)

(* AUTO-SWEEP HARM: a prompt the user aborted must never be re-admitted and
   re-executed automatically. An end-of-run sweep that re-ingests orphaned
   "queued" markers violates this. *)
AbortedNotRequeued ==
  \A p \in aborted: ~InQueue(p)

(* The observable defect: after a prompt is accepted it must not remain
   "will be considered" forever. Any transition that drops ownership (abort,
   failure, restart) or consumes the prompt must eventually clear the marker. *)
EventuallyNotQueued ==
  \A p \in Prompts: WasAdmitted(p) => <> (msg[p] # "queued")

=============================================================================
