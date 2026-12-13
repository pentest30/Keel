---
name: review-reliability
description: Reviews how a codebase commits a business decision and makes it visible to others (transactions, outbox tables, relays, broker publishes, change data capture, consumers, deduplication, retries). Maps the flow with file-and-line evidence for every fact, searches for failure scenarios that lose, duplicate, reorder or half-apply work, and reports the verdict, the evidence and the questions that decide it. Use when asked whether a service can lose, duplicate or reorder events, or to audit an outbox, relay, CDC or dual-write implementation.
---

# Review the reliability of a flow

A flow that commits a decision and tells others about it fails in ways tests rarely show:
a crash between two steps, an acknowledgement that never arrives, a client that retries,
a transaction that rolls back, a broker or partner down for a while, two instances
running at once. This skill reviews one flow against those faults. It builds the facts of
the flow from the code, each linked to the lines that show it, so a reviewer can check
the facts instead of trusting them, then searches for scenarios that break the flow's
guarantees.

## Output

- `<flow>.facts.md`: the facts of the flow (commit point, request path, workers,
  consumers, failure handling, preconditions), each with its evidence.
- A report shaped like [references/report-template.md](references/report-template.md).

Save the files where the user says; by default in a `review/` folder at the root of the
repository being reviewed. Do not commit them unless asked.

## Rules

1. Describe what the code does, not what it should do or what its comments say. Never
   assume a mechanism the code does not show.
2. Every fact cites evidence you read yourself: a path from the repository root, the
   first and last line, a short quote copied exactly (for a range, its key line), and a
   note in the user's language saying why it supports the fact. Never cite a file you did
   not open; never guess a line number. When a fact is a conservative choice rather than
   something you observed (a consumer outside the code is assumed not to deduplicate and
   to acknowledge even when its handler fails, say), write "conservative choice, not
   observed" in the note.
3. A capability of a platform (an atomic transaction, a unique index, a broker's
   confirmation) is unknown until evidence shows it: code, configuration, or the
   vendor's documentation for the version in use. A framework's reputation is not
   evidence. When you cannot open the documentation, cite the code that relies on the
   behavior and the version in use (from the project file), and say in the note that the
   documentation was not consulted.
4. Consider every fault listed below unless evidence shows it cannot happen, and cite
   that evidence. A transport without acknowledgements still has the fault "the send
   succeeds but its sender does not record it".
5. When the code holds two paths for one flow (two publishers, an old relay beside a new
   one), review the one the user names, or ask. If you cannot ask, review the path that
   writes where the consumer reads; if configuration decides, the one the code presents
   as active. Say which and why, make its activation a question, and list the other path
   in the report.
6. When you cannot settle how the code behaves, say so under "Outside the review" rather
   than guessing.
7. Never copy a secret, a credential or personal data into a quote: cite the lines and
   describe them in the note. Personal data also hides in comments of production code,
   such as an incident note that names a customer: when the key line of a range holds it,
   quote another line of the range. In tests and data folders, search for file names
   first and open only what you need: search results show data too.

## The faults to consider

- **A crash** of a process at any point: between two writes, between a send and its
  record, between an effect and its acknowledgement. Durable state survives; memory is
  lost. One crash per scenario unless the code invites more.
- **A lost acknowledgement or response**: a send that succeeds without its sender
  learning it (a timeout, a lost response, a failed write of the record).
- **A client retry**: the caller sends the same request again after a failure or a
  timeout.
- **A rollback**: a local transaction fails and rolls back.
- **An outage**: a broker or a partner unavailable for a while.
- **Concurrency**: two requests competing for the same resource; two instances of a job
  running at once.
- **A permanent error**: a row or message that fails every time (a poison message).

## The guarantees to check

Choose the ones that apply to the flow and say why; the choice belongs to the user.
1. Nothing is visible to others before the decision is committed, and nothing is
   published for a decision that rolled back.
2. A committed decision is never lost: its event is eventually published. When the
   business allows a definitive failure, the flow must end either fully done or fully
   undone, and the caller must learn which.
3. The consumer applies each decision's effect at most once.
4. The consumer eventually applies the effect of each committed decision.
5. A committed decision is never revoked, unless the business says how.
6. A rule that can refuse the decision (a stock, a balance, a unique resource) holds
   under concurrent requests.
7. When the consumer depends on order, one aggregate's events are applied in order.

## Procedure

### 1. Choose one flow

A flow is one business operation that commits a decision and makes it visible to another
party: an order confirmed and an event published, a job recorded and a file dropped for a
partner. If the user did not name one, list the candidates you find (entry point, what it
commits, what it publishes) and ask which to review.

### 2. Map the flow

Follow the operation from its entry point to the consumer's effect.
[references/code-signs.md](references/code-signs.md) lists what to search for in common
stacks. Write down the file and lines of each finding:

- **Commit point**: the transaction (or broker append, or journal append) that makes the
  decision authoritative; what it writes (the business effect, an outbox row, change
  history); whether a business rule is checked inside it, only read before it, or absent.
- **Request path**: every other step the handler runs, in order, and which ones reach a
  broker, a partner or a file share.
- **Recovery**: outbox tables and the jobs that read them; when a relay marks a row sent
  (after the send succeeds, or before); jobs that purge rows, and whether they purge sent
  rows only; change data capture.
- **Failure handling**: what a relay does when a row fails: it retries, undoes what it
  did, releases what the request reserved, or gives up, and on which errors (an outage
  only, or any error, a permanent one included); whether one failing row or step stops
  the whole pass, and what else runs before the relay in the same job; whether the relay
  checks the decision again before it sends.
- **Consumers**: for each one, how it applies the effect; how it recognizes a copy it
  already applied (an operation id, a business key); whether that record and the effect
  commit together; when it acknowledges, including when its handler fails; whether every
  copy of an event carries the same identity. Look for the consumer's code in the
  repository before treating it as outside the code: a service called over HTTP often
  lives next to its caller, and its code settles what it does with a repeat.
- **Retries and order**: client retries with the same operation id; redelivery; whether
  one aggregate's events must be applied in order, and what keeps them in order.
- **Preconditions**: what must hold for the flow to run at all, such as a job registered
  by configuration or the folder a consumer reads. Each one you cannot confirm is a
  question for the report.

Stop when every hop from the commit to the consumer's effect is accounted for. A hop you
could not find is a question, not an assumption.

### 3. Write the facts

Write `<flow>.facts.md`: one row per fact (the commit point, each request-path step, each
worker, each consumer, the failure handling, each precondition), with its evidence as
rule 2 says. These shapes recur; name them in plain words:

- A business row in a waiting status (`Pending`, `Planned`) that a job later reads plays
  the part of an outbox row.
- A job that reads such rows and calls a partner's API itself, with no broker, is a
  relay: the partner's response confirms the send and acknowledges the effect, and the
  job's next pass is the redelivery.
- A rule read before the transaction, whose write fails if the row changed since (a
  version column, a conditional update), is checked inside the transaction.
- A consumer that records the event's id, or finds its earlier record by a business key
  every copy carries, in the same transaction as the effect, deduplicates. A lookup
  outside that transaction, or guarded by an in-process lock only, does not.
- A consumer or a sender that replaces by key (deletes, then creates again) redoes the
  effect rather than adding a second one, unless the replacement can leave two (a window
  between the delete and the create, a lookup that misses a fresh record).
- A catch-all inside the transaction that returns normally commits what was written
  before the failure.
- A relay that marks a row sent without waiting for the broker's confirmation loses a
  message the broker drops.
- A relay that gives up on a row after failed retries loses the event; if it also
  releases what the request reserved, it revokes the decision.
- A consumer that acknowledges a delivery whose handler failed drops it.
- A file written to a share and picked up on a schedule: the write is a publication, the
  pickup a consumer without acknowledgement, which reads the file again while it stays.

### 4. Search for failure scenarios

For each chosen guarantee, walk each fault through the facts: between which two lines can
the fault fall, and what state does it leave? Write each scenario that breaks a guarantee
as numbered steps, each citing the code, ending with the broken guarantee. Prefer the
scenario that needs the fewest faults, and say when it needs no crash at all. Check each
step against the code before keeping the scenario. When a scenario depends on something
outside the code (a partner's behavior), it is conditional: say what it depends on.

These patterns often hide a scenario; look for them:
- one send that reaches several targets in turn, stopped at the first failure: the work
  can be left half done;
- a failed attempt that undoes what it did (a compensation): what it cannot undo (an
  effect whose identity the sender never received), and what is left when the
  compensation fails, swallows its errors or never runs (a crash);
- a compensation triggered by an error from the final write, which may have committed
  anyway: it can undo an effect the database records as done;
- a relay that gives up on any error, a permanent one included: it loses work without
  any outage;
- a relay whose pass stops at the first failing row, or behind other work in the same
  job: one stuck row blocks the others;
- two relay instances that can take the same row (a read without a lock or a conditional
  claim): the row is sent twice.

For each guarantee you found no scenario for, say which faults you walked and why each
fails to break it.

### 5. Decide the verdict

- **VERIFIED**: no scenario breaks a chosen guarantee under the faults considered.
- **REJECTED**: a scenario breaks one, using only what the code shows or conservative
  choices.
- **CONDITIONAL**: whether a scenario breaks one depends on facts nobody knows yet (a
  capability, a partner's behavior).
- **INCONCLUSIVE**: you could not settle it.

### 6. Find the decisive questions

For each fact you could not settle, decide whether its answer would change the verdict.
Ask only those, translated into the domain's terms: the question, who can answer it (a
role, such as the database administrators or the partner), and the verdict each answer
leads to. Then list the facts whose answer changes nothing, and the facts the code
settles. When no answer can make the current flow safe, say so, then give the questions
that decide the changes you propose.

### 7. When the flow is not safe

Propose the smallest set of changes that makes every chosen guarantee hold, each in plain
words, and the order in which to deploy them so that no intermediate state breaks a
guarantee that held before. A change that needs a capability nobody has confirmed (a
partner that can deduplicate) is conditional: say on what. Ask which durable records
exist today, such as unsent or failed rows, and what the first change would do with them.
Present the changes as options; the decision belongs to the team.

### 8. Report

Fill [references/report-template.md](references/report-template.md). A VERIFIED verdict
holds for the faults and facts considered: say both.
