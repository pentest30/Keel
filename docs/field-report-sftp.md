# Field report: file drop over SFTP with scheduled pickup

**Status: backlog.** This note records what a real case taught about Keel. Nothing
here is implemented yet.

## The case

The case is anonymized. An operator generates CSV files of call records from the
database that is its system of record, and drops them on an SFTP server. A partner
collects them at fixed times. There is no acknowledgement, and the files stay on the
server after pickup.

The design under review:

- One transaction writes the business effect and the outbox row together:
  `DB_COMMIT[effect+outbox]`.
- A relay writes the CSV file, then marks the row as sent.
- On the partner's side, the consumer deduplicates by file name only.

To express it in Keel, writing a file counts as a publication and the partner's pickup
counts as a consumer that never acknowledges.

## What Keel produced

- **The current design is REJECTED on INV-04**, which requires the business effect to
  happen at most once.
- **The stable-file-name variant is CONDITIONAL.** It requires atomic deduplication on
  the consumer side (`atomic_deduplication`, declared `unknown`).
- **Synthesis verified 126 candidates and kept one minimal design:**
  `db:C.eo|orelay|dedup`, a transactional outbox with an idempotent consumer.
- **Without consumer deduplication, there is no valid solution.** The minimal
  relaxations that change a single constraint are to drop INV-04 or to make atomic
  consumer deduplication available. The others drop several properties at once.

The MCP tools (`keel_verify`, `keel_synthesize`) reproduce these results from the same
input files.

## What worked well

- **CONDITIONAL names the unknown capability.** That turned directly into a precise
  question for the partner: do you record the file's identity and import its content in
  one atomic step?
- **Minimal relaxations make the trade-off visible.** Either accept duplicates (drop
  INV-04) or get deduplication from the partner.

## Limits met (checked in the code)

### 1. The event identity is assumed stable

In `src/model.rs`, `consumer()` keeps the deduplication record per operation
(`Durable::dedup`, one per operation `e`). Every redelivered copy therefore carries the
same identity.

The real defect was a relay that re-emits the same content under a new file name on
each attempt. In that case the consumer's atomic deduplication protects against
nothing, because every copy looks new. Keel could not express this, so the case was
filed under "consumer without deduplication". The verdict was right, but for another
reason.

**Proposal:** a `stable_id: true | false` field on `outbox_relay`. With `false`, each
attempt is a new identity for the consumer.

### 2. Only two deduplication modes

`src/protocol.rs` has `Dedup::None` and `Dedup::Atomic`. Two common modes are missing:

- **`replace_by_key`:** delete by key, re-import, then record the key. This is not
  atomic, but it converges: a stop half-way is repaired on the next pass. Today Keel
  demands a stronger condition than this design needs.
- **`watermark`:** the consumer takes the files newer than its last pickup. With this
  mode a stable name is not enough, because a rewritten file is read again. Keel could
  demonstrate that.

**Proposal:** `dedup: none | atomic | replace_by_key | watermark`.

### 3. No direct equivalent for "file drop and scheduled pickup"

This transport is common in telecom, billing and banking (SFTP, file shares). To
express it today, the file write must be read as a publication and the pickup as a
consumer without acknowledgement.

**Proposal:** an anonymized reference example in `examples/`, or a dedicated transport
type.

### 4. The synthesis output is noisy

The CLI prints the table of pruning rules on every `keel synthesize`. It belongs behind
`--verbose`. The CLI is unchanged for now. The MCP tool `keel_synthesize` already returns
the pruning rules only with `verbose: true`.

### 5. The granularity is right

Keel does not distinguish recording at the end of a batch from recording file by file.
That choice changes the size of the risk window, not the class of the design. This is
consistent with a tool for choosing an architecture, so it is not a problem.

### 6. Next family: the inbox

The inbox is the consumer half of the outbox. Points 1 and 2 belong there naturally.

### 7. Idea: list the assumptions to confirm with third parties

Keel could generate the list of assumptions that third parties must confirm, from the
capabilities declared `unknown`. Each one is a question for whoever runs that piece of
infrastructure. `keel_verify` already returns `unknown_capabilities` for one design; the
idea is a consolidated list per problem.
