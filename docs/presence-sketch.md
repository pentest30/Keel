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
  had to match the run without it;
- a later hole, `excl`, a one-line change that a reading of the code proposed. Its 76
  predictions were frozen before it ran, and all of them held.

Of 32 predicted `converge` verdicts, 27 held and 5 did not. All 5 failed for one cause.
A review of the model had asked the question before the run: can a heartbeat begun while
the connection is live end after its close? The predictions had not drawn its
consequence; the exploration found it, and the framework's source confirmed it is
realistic:
- In ASP.NET Core SignalR 8, the disconnect path only tries to take the invocation slot
  before it calls `OnDisconnectedAsync`: it does not wait for a hub call in progress.
- But the connection's read loop runs each call inline up to its first real await before
  it reads the next message, so before it sees the close.
- So the later steps of a heartbeat can be handled after the close handler; a first step
  that comes before any real await cannot.

Two hypotheses say how much of a heartbeat comes before the close handler:
`heartbeat_write_before_close`, its first step (the entry write); `heartbeat_before_close`,
all of it, which implies the first. With `heartbeat_before_close` assumed, the 5 verdicts
match the predictions.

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

(Excerpt; `keel sketch --presence` prints all 48 designs.)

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

## The close handler leaves its own connection out (`excl`)

A reading of the code proposed a one-line change. The registry's read already takes a
connection to leave out, and the close handler did not pass its own. With `excl`, the
close handler's read leaves out its own connection's entry, which a late heartbeat may
have written back. The change matters only in `separate` without `tomb`. Elsewhere, the
close handler never sees its own entry: one script removes it and reads, or the mark stops
the late heartbeat. A test checks that the graph is the same there.

- **1 connection:** the late-heartbeat trace is gone. `separate+loaded+excl` holds with no
  fault and under `lapse`. A connection that dies with no close handler still leaves the
  user online.
- **2 connections:** every design without a reconciler still fails. `--every-end` shows
  two kinds of wrong end:
  - offline while a connection is live: the stale read, unchanged;
  - online with no connection. The late heartbeat of `c1` writes its entry back after
    `c1`'s close handler read. `c2`'s close handler leaves `c2` out but counts `c1`'s
    entry. The entry expires, and nothing recomputes the status.
- **With a reconciler,** every design holds, as without `excl`.

The check prints only the shortest counterexample, here the stale read. `--every-end` was
added to see the other kind: a change that removes one wrong end can leave another.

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
<name>=<path>]... [--json]` reads each cited file at its revision (`git show`) and looks
for the quote, whitespace aside, within the cited lines. Each citation is then in one of
four states:

- `found`: the quote is within the cited lines;
- `elsewhere`: the file holds the quote, not within the cited lines. The check gives the
  lines it starts at, three at most;
- `missing`: the file does not hold the quote;
- `unreadable`: the citation could not be checked. It names no line or no quote (a
  document, a person), the sources name no commit, no clone of its repository is given,
  or the revision or the path is not in the clone. The reason names no directory.

It fails unless every citation is found in its lines. `--json` writes one row per
citation (`id`, `fact`, `citation`, `state`, `lines`, `detail`): the rows the web
interface's sources route gives.

- `--sources <file>`: each step of a counterexample cites the code of its kind, and the
  run lists the kinds that no source cites. A kind that only a proposed design takes has
  no code yet.
- A hypothesis that no source supports or contradicts is explored both ways, as in the
  catalogue's ablation: each verdict is the same both ways, or CONDITIONAL when it holds
  one way and fails the other, so it rests on the hypothesis. The matrix shows these
  verdicts first, with a count, then each way for information and the CONDITIONAL list;
  one design ends with a line per property. With `--json`, the output is then
  `{"unsettled", "verdicts", "runs"}` (or `"checks"` for one design), each verdict with
  its value each way. `--assume <h>` or `--withdraw <h>` chooses;
  `--heartbeat-before-close` assumes `heartbeat_before_close`. Assuming it while
  withdrawing `heartbeat_write_before_close` is an error.
- `--export` (with `--design`): each counterexample as JSON, to write a test from it or
  to review it against the code. It lists the actors; each step with its actor, kind,
  text, state, whether it is a fault, and the code it models. It also gives the steps
  that repeat forever, the kinds no source cites, and the hypotheses assumed and withdrawn.
- `--every-end` (with `--design`): for `converge`, one counterexample per kind of wrong end
  (the row's status against the expected one), the shortest of each kind.
- Each step of the export gives its state twice: `state`, the line the text shows, and
  `fields`, the same state part by part (`row`, `row version`, `registry c1`,
  `connected`), so that a reader can tell what a step changed.
- `--report <file>` (the matrix, without `--design`): the same run also writes its run
  report, a JSON document the web interface reads (schema 1, printed by `keel schema
  report`; the format is the same for every sketch). It holds the identity of the run
  (the sketch's digest, the bounds, the state budget, the Keel and the command, the
  sources file's digest), the hypotheses by key with how the run used them and their
  citations by id (`step.close.read/0`), the scenarios (`conv/none`... `manual`) and the
  designs, one matrix per set of values of the hypotheses, the verdicts over them
  (CONDITIONAL computed by Keel), the minimal designs, and each counterexample in the
  export's format, referenced from its cell. The text output does not change.
- `--every-value` (the matrix): also runs the values of the hypotheses that the sources or
  the command line rule out, one set at a time, and prints their matrices after the usual
  output, for comparison. In the report, they are `compared` sets; the set the sources
  settle is the `reference`, and `combined` gives the verdicts over every set, which says
  which cells would rest on the hypotheses if nothing settled them.
- `keel predictions freeze <file>` records the file's SHA-256 and the time before the
  calculation. `--predictions <file>` then refuses predictions that are not frozen or
  have changed since, computes each predicted verdict, and prints the hits, the misses,
  how often each confidence band was right, and why each miss was predicted. A
  prediction may expect `conditional` when neither the predictions nor the sources
  settle the hypothesis; once it is settled, expecting `conditional` is an input error.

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
  say INCONCLUSIVE; the saga and outbox sketches explore without limit. Only this sketch
  names hypotheses, so only it can say CONDITIONAL. Its ablation explores every value of
  the hypotheses no source settles, at most three runs (neither, the entry write first,
  the whole heartbeat first); the catalogue's removes each hypothesis in turn.
- A CONDITIONAL verdict is only as good as the hypothesis's statement. When the
  statement is coarser than the system, as below, the verdict it rests on can be exact
  neither way.

- Bounded: 2 connections for every design and 3 for the five above, each fault at most
  once, one reconciler.
- No time: "converge" means "ends right". How long the status stays wrong (the
  reconciler's period, the entries' time to live) is not measured.
- The hypothesis used to be one, `heartbeat_before_close`, which is coarser than the
  framework: a heartbeat whose entry write comes before any real await issues that write
  before the close handler starts (on one cache connection, it then reaches the cache
  before the removal), but its later steps can come after. With one hypothesis, the
  verdicts of the designs whose heartbeat recomputes (`hb`) were exact in neither column.
  Split, `heartbeat_write_before_close` says what the framework gives.
  - Where the heartbeat only writes its entry (no `hb`), the two hypotheses are the same.
  - Where it recomputes (`hb`), the entry write first leaves a late recompute: the
    heartbeat reads its own fresh entry before the close handler removes it, and saves
    online after the close handler saved offline.
- A test against the real code base, with both sides held at the right points,
  reproduced the late-heartbeat trace. It never appeared in 1,000 runs without holding,
  nor in 200 runs with the heartbeat queued behind another call of the same client.
- Notifications to the user's contacts are outside this model.
