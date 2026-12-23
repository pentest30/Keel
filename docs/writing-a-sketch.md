# Writing a sketch

A sketch is a small model of one flow, in a JSON file. Keel tries every order of its steps, faults
included, and gives the shortest run that breaks a property. This guide says how to write a sketch
whose verdict means something. [sketch-format.md](sketch-format.md) is the reference for each field.

The examples come from [`sketches/cache-aside.sketch.json`](sketches/cache-aside.sketch.json): a
reader that misses the cache loads the value from the database and puts it in the cache; a writer
updates the database and deletes the cache entry.

## 1. Before the file

Write four things in plain words. If one of them is hard to write, the model is not ready.

1. **The question.** One sentence that can be true or false: "once everyone stops, the cache does
   not hold an old value".
2. **The stores**, and only what the question needs from each: the version in the database, the
   version in the cache.
3. **The programs**, and for each one the list of its waits, in order: read the cache, read the
   database, write the cache.
4. **What you leave out.** Put it in the file's `note`: a reader of the verdict must see it.
   Cache-aside has no expiry, so it says nothing about a cache whose entries expire.

Choose one flow, and the smallest one that can go wrong. Two programs that share two stores are
already a good case.

## 2. The file, in the order that is easiest to write

### The stores: `state`

```json
    { "name": "db", "type": "ordinal" },
    { "name": "cache", "type": "ordinal?" },
```

- A version, a date or a counter that is only compared is an `ordinal`. `new` gives a value greater
  than all the others. Do not model the number itself: there is no arithmetic.
- `?` adds "nothing there": an entry that is absent.
- A status is an enum. Give it only the values that change what a program does.

### The programs: `runs`

One step for each wait. Cut wherever another program could act in between (rules 1 and 2 below).

```json
        { "key": "reader.load", "text": "the reader reads the value from the database",
          "do": ["seen = db"],
          "label": "{run} reads the database" },
```

- What a program remembers between two steps is a **local** (`seen`). Most races are a local that has
  become old: the program acts on what it read, not on what is there now.
- `text` says what the step does in general, `label` what it did in one run. Counterexamples are
  made of labels: write them as you would tell the story to a colleague.

### What starts them: `actions`

```json
      "guard": "wphase[w] == waiting",
      "do": ["wphase[w] = writing"],
```

A caller, a user, a timer. `steady` answers one question: if this stays possible, does it surely
happen?

- **`true`** for a program in progress: it goes on.
- **`false`** for a caller: it may never call. If you say `true`, the model counts on that call to
  repair things.

### The faults: `faults`

A crash, a lost message, with a budget: how many times in one run. One is often enough to break a
design, and each one more costs many states.

### The question: `properties`

```json
    { "name": "converge", "converge": "view != stale",
```

- **`converge`**: true at the end, once callers and faults stop. Use it when a wrong value may show
  for a moment.
- **`always`**: true at every moment. Use it for what must never happen, even briefly.

### The variants: `holes`

Each choice you hesitate about is a hole, with the code as it stands in `as_built`. Keel then checks
every combination and gives the smallest changes that hold.

```json
    { "name": "invalidate", "options": ["after", "before", "double"], "as_built": "after", "within": [["before", "double"]],
```

### The sizes: `params`

Two of each index are worth the cost: many races need two writers. `symmetric: true` says that the
indices are interchangeable, and saves most of the states.

## 3. Five rules, or the verdict means nothing

**1. One step is one real wait**, or one atomic operation of the store. If the real system can do
something else in between, the model needs a boundary there.

> If the reader loaded the value and filled the cache in one step, the race would not exist in the
> model. It would still exist in the code.

**2. Group two operations only when the store guarantees it**: a transaction, a script run by the
cache. Cite that guarantee. "It is fast" is not one.

> The fill of the variant `versioned` compares and writes in one step. That is right for a cache that
> has such an operation, and wrong for a `GET` followed by a `SET`.

**3. Every step cites the code it models**, or is listed as having no source. The citations go in a
file of their own, kept with the code (section 7).

**4. Every hypothesis says what it excludes**, and its citation shows the mechanism, not only a line
that exists. Cut a hypothesis where the guarantee really stops.

> In the presence case, "a heartbeat ends before the close" was too wide: the framework guarantees
> only its first step. The defect was in the rest.

**5. Give the limits with the verdict**: how many of each index, how many faults, the state budget.
"Holds" means "holds for two readers, two writers and one crash".

## 4. What a file must not hide

Three things have a place of their own, because hidden elsewhere they would make a verdict too good.

| What | Where it goes | Not there |
|---|---|---|
| "This always comes before that" | a **hypothesis**, with a statement | in a program: `keel sketch check` refuses an `if` that reads a shared store |
| "This can fail" | a **fault**, with a budget | in a branch of a program |
| "I have no source for this" | the hypothesis **without a source**: Keel explores it both ways | in a `note`, assumed in silence |

```json
      "statement": "a reader that has read the database fills the cache before any writer deletes the entry after its update: the window between the read and the fill is short",
```

This is the usual reason given for not fixing the race. Written as a hypothesis, it can be tried
both ways. A verdict that needs it is `CONDITIONAL`, never "holds".

## 5. Check, predict, run

```bash
keel sketch check flow.sketch.json                        # names, types, structure: no exploration
keel predictions freeze p.json --sketch flow.sketch.json  # your verdicts, before Keel's
keel sketch flow.sketch.json --predictions p.json         # each prediction against the result
keel sketch flow.sketch.json                              # every variant, every scenario
keel sketch flow.sketch.json --design after+plain --faults crash   # one variant, with its trace
```

**Predict before you run.** A result you read first always looks obvious. A prediction that turns out
wrong shows either something you did not know about the system, or a mistake in the model. Freezing
records the SHA-256 of the predictions and of the sketch: neither can change afterwards without being
seen. If the model has to change, write new predictions for the new model, and keep the old ones.

**Keep a control.** At least one variant should have an answer you already know, such as the defect
that made you write the sketch. If Keel does not find it, the model is wrong.

**Doubt a verdict that is too good.** When every variant holds, look for two steps written as one, a
caller that is `steady`, or a program that never starts.

## 6. Read the result

| Verdict | What it means | What to do |
|---|---|---|
| **holds** | no run breaks the property, at these sizes and with these faults | say the sizes with it |
| **FAILS** | one run breaks it, and Keel gives the shortest | read the run, then find it in the code |
| **CONDITIONAL** | it depends on a hypothesis nobody has a source for | find a source, or choose a design that does without it |
| **inconclusive** | the state budget ran out | smaller sizes, or a larger `--max-states` |

The code as built, when nothing says that a reader is fast:

```text
    - a caller asks r1 for the key
    - r1 reader misses the cache
    - r1 reader reads the database
    - a caller asks w1 to change the value
    - w1 writer updates the database
    - w1 writer deletes the cache entry
    - r1 reader fills the cache with what it read (stale)
    then no steady step is left: the cache stays stale
```

Read it backwards. The last step is where it goes wrong, and the step that made it possible is
earlier: the reader's load, before the update. Here a lease breaks the link: the delete cancels the
fills that began before it.

A run is a story to look for in the code, not yet a defect. Check that each step really is a wait
there, and that nothing the model left out prevents it. All the results of this case are in
[RESULTS.md](../validation/sketch/cache-aside/RESULTS.md).

## 7. Tie the model to the code

- **Citations.** A sources file ties each step to lines of code (`--sources`), and `keel sources
  check` says when the code has moved ([sketch-format.md, section 15](sketch-format.md#15-sources-export-and-predictions)).
- **Omissions.** The effects inventory lists what C# code does outside that the sketch does not say
  ([effects-format.md](effects-format.md)).
- **Real runs.** A replay says whether the sketch can explain what a program was seen to do
  ([trace-format.md](trace-format.md)).

None of these proves that the model is complete. Each one can show that it is not.
