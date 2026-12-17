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
- two new holes, `tomb` and the `guarded` write, each with its own predictions written
  before it ran;
- a symmetry reduction (connections are interchangeable), whose verdicts at 2 connections
  had to match the run without it.

Of 32 predicted `converge` verdicts, 27 held and 5 did not. All 5 failed for one cause.
A review of the model had asked the question before the run: can a heartbeat begun while
the connection is live end after its close? The predictions had not drawn its
consequence; the exploration found it, and the framework's source confirmed it is
realistic:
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
separate+guarded+rec          holds  holds  holds  holds  holds
```

(Excerpt; `keel sketch --presence` prints all 40 designs.)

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
- **The user's own status needs a guard evaluated by the update, not a version.** Every
  design whose save is judged on the value loaded overwrites busy, the reconciler
  included. An update that only checks the row's status as it writes (`guarded`, with no
  load and no version), with a reconciler, ends right under every fault and keeps busy.
- **So versions are needed for neither property.** What remains for them is how long the
  status stays wrong before the reconciler's next pass, which the model does not measure.

## Results: 3 connections

With connections interchangeable, a state is hashed as the least of its permutations. At
2 connections this left the verdicts of the 24 earlier designs unchanged, under both
hypotheses; the one inconclusive verdict (`separate+loaded+hb+rec`, both faults) now
holds. At 3 connections, with a budget of 15 million states:

```
design                        none   lapse  crash  both          manual
separate+loaded (as built)    FAILS  FAILS  FAILS  FAILS         -
separate+loaded+rec           holds  holds  holds  inconclusive  FAILS
atomic+versioned+tomb         holds  FAILS  FAILS  FAILS         -
atomic+versioned+rec          holds  holds  holds  holds         holds
separate+guarded+rec          holds  holds  holds  holds         holds
```

The two designs that hold everything at 2 connections hold everything at 3, with every
verdict reached (at most 8.6 million states).

## Sources, hypotheses, export and predictions

Each step of the sketch has a kind (`open.entry`, `close.read`, `heartbeat.entry`,
`cache.expiry`, `fault.lapse`...; `STEPS` in `src/sketch_presence.rs` lists the 33). A
sources file, kept with the code base it cites and not in this repository, says which
code each kind models, and what supports or contradicts each hypothesis:

```json
{
  "about": "the code base and its version",
  "commit": "the commit or tag the paths are read at",
  "evidence": {
    "step.close.read": [{ "source": "src/ConnectionRegistry.cs", "line": 20, "end_line": 31,
                          "quote": "var entries = await cache.ReadAll(userKey);" }]
  },
  "contradicted_by": {
    "heartbeat_before_close": [{ "source": "some/framework@v1.2.3:src/Connection.cs",
                                 "line": 120, "quote": "...", "note": "why it does not hold" }]
  }
}
```

A source is a path of the code base, read at `commit`, or `<name>@<revision>:<path>` in
another repository. `keel sources check <sources.json> <repository> [--repo
<name>=<path>]...` reads each cited file at its revision (`git show`) and looks for the
quote, whitespace aside, within the cited lines. It fails on a citation whose quote is
not there, and says where in the file it is when it moved.

- `--sources <file>`: each step of a counterexample cites the code of its kind, and the
  run lists the kinds that no source cites. A kind that only a proposed design takes has
  no code yet.
- A hypothesis that no source supports or contradicts is explored both ways: the run
  computes both matrices, or both checks of one design, and says which verdicts depend
  on it. `--assume <h>` or `--withdraw <h>` chooses; `--heartbeat-before-close` assumes it.
- `--export` (with `--design`): each counterexample as JSON, to write a test from it or
  to review it against the code. It lists the actors; each step with its actor, kind,
  text, state, whether it is a fault, and the code it models. It also gives the steps
  that repeat forever, the kinds no source cites, and the hypotheses assumed and withdrawn.
- `keel predictions freeze <file>` records the file's SHA-256 and the time before the
  calculation. `--predictions <file>` then refuses predictions that are not frozen or
  have changed since, computes each predicted verdict, and prints the hits, the misses,
  how often each confidence band was right, and why each miss was predicted.

Who found what (the question, the model, the code reading) is still written by hand.

## What Keel's vocabulary lacks

The catalogue cannot state this case. It would need:
- two stores, with a decision read in one and written in the other;
- entries that expire;
- calls that arrive late, after the close of the connection that sent them.

This sketch checks one such case by hand; the vocabulary is not implemented.

## Limits

- The sketches share the kernel's exploration, shortest traces and component searches,
  not everything the catalogue has. Only this sketch sets a state budget, so only it can
  say INCONCLUSIVE; the saga and outbox sketches explore without limit. No sketch has
  the catalogue's ablation: a verdict that depends on a hypothesis no source settles is
  given for each value of the hypothesis, not as one CONDITIONAL verdict. That is the
  next step.

- Bounded: 2 connections for every design and 3 for the five above, each fault at most
  once, one reconciler.
- No time: "converge" means "ends right". How long the status stays wrong (the
  reconciler's period, the entries' time to live) is not measured.
- How often the late heartbeat occurs in practice is not known: the window lies between
  the close handler's removal and its read.
- Notifications to the user's contacts are outside this model.
