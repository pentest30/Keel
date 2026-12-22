// The names of a design's steps and workers. The cases are the forms Keel's own text writes
// for them (`Step::describe` and `Worker::describe`, src/protocol.rs).
import type { ProtocolStep, ProtocolWorker } from "./types";
import { diagramText, isCommitPoint, stepWords, workerWords } from "./words";

const STEPS: readonly (readonly [ProtocolStep, string, string])[] = [
  [
    { primitive: "db_commit", check: true, effect: true, outbox: true, history: false },
    "DB_COMMIT",
    "check + effect + outbox row",
  ],
  [{ primitive: "db_commit", history: true }, "DB_COMMIT", "change history"],
  [
    { primitive: "db_commit", effect: true, swallows_errors: true },
    "DB_COMMIT",
    "effect, a failed write ignored",
  ],
  [{ primitive: "db_commit" }, "DB_COMMIT", "commit"],
  [{ primitive: "append", guard: true }, "APPEND", "expected-version guard"],
  [{ primitive: "journal", guard: false }, "JOURNAL", "unguarded"],
  [{ primitive: "stage" }, "STAGE", "invisible staged event"],
  [{ primitive: "read_check" }, "READ_CHECK", "unlocked read"],
  [{ primitive: "dispatch" }, "DISPATCH", "row read and sent on the request path"],
  [{ primitive: "something_new" }, "SOMETHING_NEW", ""],
];

const WORKERS: readonly (readonly [ProtocolWorker, string])[] = [
  [{ worker: "outbox_relay", ordered: false }, "outbox relay"],
  [{ worker: "outbox_relay", ordered: true }, "outbox relay (ordered)"],
  [
    { worker: "outbox_relay", ordered: true, positional: true },
    "outbox relay (replay from position)",
  ],
  [
    { worker: "outbox_relay", unconfirmed: true, gives_up: true, skips_aged: true },
    "outbox relay (sends unconfirmed, gives up, skips aged rows)",
  ],
  [{ worker: "outbox_cleanup", require_sent: true }, "outbox cleanup (after send)"],
  [{ worker: "outbox_cleanup", require_sent: false }, "outbox cleanup (unsafe)"],
  [{ worker: "history_relay", ordered: true }, "history relay, CDC (ordered)"],
  [
    { worker: "resolver", fence: true, ordered: true, cleanup: true },
    "resolver (fenced, marker deleted after publish, ordered)",
  ],
  [{ worker: "resolver", fence: false, wait: true }, "resolver (waits for evidence)"],
  [{ worker: "resolver", fence: false }, "resolver (discards on timeout)"],
  [
    { worker: "journal_relay", ordered: true, after_projection: true },
    "journal relay (after projection, ordered)",
  ],
  [{ worker: "journal_expiry", require_done: true }, "journal expiry (after projection + publish)"],
  [{ worker: "projector" }, "projector"],
  [{ worker: "something_new" }, "something new"],
];

describe("the words of a design", () => {
  it.each(STEPS)("name the step %j", (step, title, detail) => {
    expect(stepWords(step)).toEqual({ title, detail });
  });

  it.each(WORKERS)("name the worker %j", (worker, text) => {
    expect(workerWords(worker)).toBe(text);
  });

  it("mark the step where the source of truth decides", () => {
    const commit: ProtocolStep = { primitive: "db_commit" };
    const append: ProtocolStep = { primitive: "append" };
    expect(isCommitPoint("database", commit)).toBe(true);
    expect(isCommitPoint("broker", commit)).toBe(false);
    expect(isCommitPoint("broker", append)).toBe(true);
    expect(isCommitPoint("journal", { primitive: "journal" })).toBe(true);
  });

  it("say the whole diagram in a sentence", () => {
    expect(
      diagramText({
        id: "x",
        name: "x",
        authority: "database",
        steps: [{ primitive: "stage" }, { primitive: "db_commit", effect: true }],
        workers: [{ worker: "resolver", fence: true }],
      }),
    ).toBe(
      "Request path: STAGE (invisible staged event), then DB_COMMIT (effect), where the decision is made. In the background: resolver (fenced).",
    );
  });
});
