# Trace replay: the trace and the map

`keel sketch replay` says whether a sketch can explain what a program was observed to do and, when
it cannot, shows the first event it does not explain.

```
keel sketch replay <sketch> <map> <trace> [--design <code>] [--<param> <n>]... [--faults <list>]
                   [--<flag>]... [--assume <h>]... [--withdraw <h>]... [--max-states <n>] [--json]
```

It reads three files:

- **the sketch** (`*.sketch.json`, [sketch-format.md](sketch-format.md)): the model;
- **the trace** (`*.trace.json`): what the program did, in the program's own words. It names neither
  the sketch nor its steps, so the same recording can be put to another sketch;
- **the map** (`*.map.json`): what each step of the sketch looks like from outside.

An example: [`sketches/account.sketch.json`](sketches/account.sketch.json) and
[`sketches/account.map.json`](sketches/account.map.json), with the traces in
`tests/fixtures/replay/`.

## 1. The trace

```json
{
  "format": 1,
  "program": "account creation, C# teaching program",
  "recorded": { "date": "2026-12-21", "initial": "a fresh process, one call" },
  "traces": [
    { "name": "cs-13",
      "events": [
        { "event": "FIND" },
        { "event": "FIND.reply", "values": { "result": "id-2" } },
        { "event": "SAVE", "values": { "id": "id-2" } },
        { "event": "SAVE.reply", "values": { "result": "OK" } },
        { "event": "END", "values": { "outcome": "OK" } }
      ] }
  ]
}
```

| Field | Content |
|---|---|
| `program` | what ran, required |
| `recorded` | free texts about the recording, repeated in the report. The account traces say when they were recorded, from which start, and which failures the driver played |
| `traces` | one entry per execution: a `name`, used once, and its `events` |

An event is one of:

- `{event, values?}`: a name and named values, all text. Any object may carry a `note`, which is
  ignored;
- `{gap: "why"}`: events may be missing here.

**What to record.**

- **The order is the file's order.** One total order: traces of several machines, where only part
  of the order is known, are not covered.
- **Record the replies, not only the commands.** Without them the model picks the reply that suits
  it, and explains almost anything.
- **Write a value the same way each time.** The replay compares text: an identifier can be renamed,
  as long as it is renamed everywhere.
- **Use the sketch's names for its indices** (`id-1`, `id-2`), numbered as they appear. The replay
  keeps them apart, even on an index the sketch declares `symmetric`. An action marked `lowest`
  takes the indices in order, so the trace must too.
- **Start where the sketch starts.** A sketch has one initial state.

For a C# program, `keel sketch effects --map` lists the lines where each event is to be recorded
([effects-format.md](effects-format.md)).

## 2. The map

An excerpt:

```json
{
  "format": 1,
  "sketch": "account",
  "steps": [
    { "step": "handler.find", "event": "FIND" },
    { "step": "handler.find_again", "event": "FIND" },
    { "step": "remote.absent", "event": "FIND.reply", "values": { "result": "NONE" } },
    { "step": "remote.found", "event": "FIND.reply", "values": { "result": "{i}" } }
  ],
  "invisible": [],
  "ends": ["END"]
}
```

| Field | Content |
|---|---|
| `sketch` | the sketch's name |
| `steps` | for each step that can be observed: its key, the event it gives, and its values |
| `invisible` | the steps nobody observes |
| `ends` | the events that end the program's work |

- **Every step key of the sketch is in `steps` or in `invisible`, once.** An invisible step makes
  the model accept more, so leaving one out is an error.
- **A value is a template** of the sketch language, read with the step's label: the same names, at
  the same moment. `{i}` is the index of an action's `for`, `{self}` that of a run.
- **Several steps may give the same event.** The first read and the read after a timeout are both
  `FIND`: the state tells them apart.
- **The actions of a fault share its key**, so they share its line of the map.

A step explains an event when the names are equal and every value the map gives is the value
observed, as text. A value that was recorded and that the map does not use is reported as not
compared.

## 3. The calculation

The replay keeps every state of the model compatible with the events so far. It starts from the
initial state, adds the states reached by invisible steps, then, for each event, moves by the steps
that explain it and adds the invisible steps again. Keeping all of them matters: an event may fit
several states, and only a later one says which was right.

It works on concrete states, without the symmetry reduction of `keel sketch <file>`: that reduction
would read `id-1` received and `id-2` saved as the same.

`--max-states` bounds the (position in the trace, state) pairs kept, for each trace. Its default is
the sketch's `max_states`.

**What is missing widens the set.** Across a `gap`, any step may have happened. A value the map gives
and the event lacks may have been anything. If no state is left even so, the trace is incompatible.
Otherwise the result is INCONCLUSIVE.

## 4. The results

| Result | Meaning |
|---|---|
| COMPATIBLE, complete | the model has a path that explains every event, and the last one is in `ends` |
| COMPATIBLE, prefix only | the same, but the last event is not in `ends`. The file stops; nothing says that the program did |
| INCOMPATIBLE | after an exhaustive search, no path explains the events up to this one |
| INCONCLUSIVE | the budget ran out before a path was found, or the recording lacks something the answer rests on |

An incompatible trace shows the longest explained prefix, the compatible states just before, the
events the model expected with their steps, and the event observed:

```
java-create-twice: INCOMPATIBLE at event 5 of 5
  explained:
     1 FIND
     2 FIND.reply result=NONE
     3 CREATE
     4 CREATE.reply result=TIMEOUT
  just before (1 compatible state):
       the handler must read again after the timeout
  expected:
       FIND  (handler.find_again)
  observed:
     5 CREATE
```

`--json` gives the same, with the SHA-256 of the three files and, per trace, a `witness`: a path of
the model that explains the prefix, invisible steps included.

Exit code: 0 when every trace is compatible, 2 otherwise, 1 on an input error.

## 5. What a result is worth

- **Accepted traces do not prove that the model covers the program.** They are a finite number of
  executions. No result of the replay is a verdict on the design.
- **Check that the sketch can say no.** Replay runs that are known to be wrong too, as the six
  mutated programs of the example. A sketch that rejects none of them says little when it accepts
  the others.
- **A rejected trace refutes the sketch, its configuration and the map together**, once the
  recording is known to be right. It does not say which one is wrong. Sizes too small, a fault not
  in `--faults` or an assumed hypothesis also reject a trace.
