# Presence sketch: a decision that reads one store and writes another

`keel sketch --presence` is an experiment apart from the catalogue, like `--saga`. It
models a case the catalogue's vocabulary cannot express. The decision to show a user
offline reads a connection registry in a cache, and writes a status row in a database.
The two kinds of operation (a connection opens, a connection closes) are not the same,
and neither store is the decision's authority.

The model, its holes, faults and properties are described at the top of
`src/sketch_presence.rs`.

## The case, as built

A chat service shows each user's presence:
- **Open handler:** adds the connection's entry to the registry, loads the status row, and
  saves `online`.
- **Close handler:** removes the entry, reads the registry, and deletes the entries it read
  as expired. If no fresh entry is left, it loads the row and saves `offline`.
- **Heartbeat:** a connected client sends one periodically. It refreshes the client's
  entry, and recreates it if it was deleted.
- **Saves:** a save writes when the new status differs from the value it loaded, whatever
  the row holds by then. It leaves a status the user set (busy) alone, judged on the
  value loaded.

## How the experiment was run

The predictions were written and hashed before the model existed, so that the exploration
could be wrong against them rather than built to agree with them. Every change to the
model after a run was logged with its reason. That came to:
- a checker bug (a graph cut at the state budget read as a counterexample);
- an inconsistency in when the server handles a heartbeat, made an explicit hypothesis;
- one new hole, `tomb`, with its own predictions written before it ran.

Of 32 predicted `converge` verdicts, 27 held and 5 did not. All 5 failed for one cause
the predictions had not considered:
- In ASP.NET Core SignalR 8, a hub method call runs without being awaited by the
  connection's read loop.
- The disconnect path only tries to take the invocation slot before it calls
  `OnDisconnectedAsync`.
- So a heartbeat sent just before the close can be handled after the close handler.

The hypothesis `heartbeat_before_close` states the opposite. With it assumed, the 5
verdicts match the predictions.

## Results: 2 connections, `heartbeat_before_close` withdrawn

```
design                        none   lapse  crash  both   manual
separate+loaded (as built)    FAILS  FAILS  FAILS  FAILS  FAILS
separate+loaded+rec           holds  holds  holds  holds  FAILS
atomic+loaded                 FAILS  FAILS  FAILS  FAILS  FAILS
atomic+versioned              FAILS  FAILS  FAILS  FAILS  holds
atomic+versioned+tomb         holds  FAILS  FAILS  FAILS  holds
atomic+versioned+hb           FAILS  FAILS  FAILS  FAILS  holds
atomic+versioned+hb+tomb      holds  holds  FAILS  FAILS  holds
atomic+versioned+rec          holds  holds  holds  holds  holds
```

(Excerpt; `keel sketch --presence` prints all 24 designs. One verdict is inconclusive at
15 million states: `separate+loaded+hb+rec` under both faults.)

What the exploration shows:

- **As built, a closed user can stay online with one connection and no fault.**
  1. The client sends a heartbeat and closes.
  2. The close handler removes the entry, and the late heartbeat writes it back.
  3. The close handler reads its own connection as fresh, so it never saves offline.
  4. The entry expires, and nothing recomputes the status.
- **Even with heartbeats done before the close, the close handler decides on a stale read.**
  1. It reads "no connection".
  2. A new connection loads `online`, so it saves nothing.
  3. The close handler then saves offline.
- **A versioned conditional update orders the decisions but does not fix the case.** The
  late heartbeat's entry outlives its connection, so a later decision counts it. Marking
  the connection closed in the close handler's step (`tomb`) fixes that. It does not fix
  an expired entry (lapse) or a connection that dies with no close handler (crash).
- **Convergence does not need versions.** A periodic reconciler that recomputes the status
  from the registry, added to the design as built, converges under every fault. It is the
  only minimal design under `crash`.
- **The user's own status needs a condition evaluated by the update itself.** Every
  design whose save is judged on the value loaded overwrites busy, the reconciler
  included. The versioned update, which checks the row, keeps busy.

## Limits

- Bounded: 2 connections (3 for a subset), each fault at most once.
- No time: "converge" means "ends right". How long the status stays wrong (the
  reconciler's period, the entries' time to live) is not measured.
- How often the late heartbeat occurs in practice is not known: the window lies between
  the close handler's removal and its read.
- Notifications to the user's contacts are outside this model.
