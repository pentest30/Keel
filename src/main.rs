use keel::{catalog, report, spec::Problem, verify::Verdict};
use std::process::ExitCode;
use std::time::Instant;

const USAGE: &str = "\
keel — Architecture Synthesis & Trade-off Engine

USAGE:
  keel verify [--scenario <name> | --problem <file.json>]
             [--protocol <id>]... [--protocol-file <file.json>]...
             [--json] [--no-traces] [--assumptions]
                                    Main verdict from the hypothesis ablation: VERIFIED when
                                    every hypothesis a property may need has a source
                                    (evidence assumes.<name>), CONDITIONAL while one has
                                    none, REJECTED when contradicted_by names one it needs;
                                    the worst case (no hypothesis) is shown as information
  keel synthesize [--scenario <name> | --problem <file.json>] [--max-steps <n>]
                [--json] [--traces] [--assumptions] [--all]
  keel repair (--protocol <id> | --protocol-file <file.json>) [--scenario <name> | --problem <file.json>]
              [--slack <n>] [--json]
                                    Smallest changes that make an existing design admissible
  keel migrate (--protocol <id> | --protocol-file <file.json>) [--to <id> | --to-file <file.json>]
               [--scenario <name> | --problem <file.json>] [--order <n,n,...>] [--json]
                                    Order the changes towards a target (by default the closest
                                    repair) so that no step breaks what held before it
  keel unknowns (--protocol <id> | --protocol-file <file.json>) [--scenario <name> | --problem <file.json>]
                [--unknown <fact>]... [--json]
                                    Which unknown facts decide the verdict: shortest tree of
                                    questions, and the ones not worth asking. Facts:
                                    design.dedup, design.acks_failures, failures.<name>, assumes.<name>,
                                    capability.<name>
  keel sources check <sources.json> <repository> [--repo <name>=<path>]... [--json]
                                    Reads each citation of a sketch's sources file at its
                                    revision (git show) and looks for its quote, whitespace
                                    aside, within its lines, then elsewhere in the file. A
                                    path is read in <repository> at the sources' commit;
                                    <name>@<revision>:<path> in the repository --repo names.
                                    --json writes a row per citation, its state found,
                                    elsewhere, missing or unreadable (not checked). Exit 1
                                    unless every citation is found in its lines.
  keel predictions freeze <file> [--sketch <sketch file>]
                                    Freezes predictions before a calculation: records the
                                    file's SHA-256 and the time (UTC) in <file>.sha256. A
                                    sketch run with --predictions <file> refuses predictions
                                    not frozen, or changed since, and compares them with its
                                    verdicts. --sketch, for predictions on a sketch file:
                                    checks their names against it and also records its SHA-256;
                                    the comparison then refuses a sketch file changed since.
                                    Required, except for presence, also a native sketch.
                                    The file (JSON): sketch, connections or params ({<size>:
                                    n}, sketch files only), hypotheses ({<h>: true|false}),
                                    predictions: [{design, faults (none, lapse+crash...),
                                    property, verdict (holds|fails|conditional), confidence
                                    (50 to 100), why}]
  keel sketch --saga [--real] [--attempts <1|2|3>] [--budget <1|2>] [--faults <list>]
                     [--commit <fails|unknown|fails,unknown>] [--delete-fails always]
                     [--props <list>] [--count-in-catch] [--no-keys] [--json]
                     [--sources <file>]
                                    Experiment, saga variant: a creation calls external systems L
                                    then P, then commits locally. Holes per system: create
                                    (plain, create-or-return, replace), find by key, record,
                                    compensation; where compensations run, whether they are
                                    owed; a reconciliation. Faults (default): crash, refusal,
                                    lost-reply, delete-fails; --commit adds commit-fails and/or
                                    commit-unknown; --delete-fails always: one resource whose
                                    every deletion fails. Properties (default): no-orphan,
                                    no-loss, at-most-once; on request: created-once,
                                    failed-is-clean, no-silent-orphan. --count-in-catch: a
                                    crashed attempt is not counted; --no-keys: the external
                                    systems accept no key. --real: the design as built (counts
                                    in the catch), its smallest fault sets, the fewest changes
                                    that make it hold, and how the runs of each design end;
                                    with --sources (a JSON file citing the code of each kind
                                    of step, step.<kind>), each step of its traces cites it
  keel sketch <file> --design <code> [--<param> <n>]... [--faults <list>] [--<flag>]...
                     [--sources <file>] [--assume <h>]... [--withdraw <h>]...
                     [--max-states <n>] [--every-end] [--json | --export]
                                    Checks one design of a sketch file: every property whose
                                    optional actors are present (--<flag>, e.g. --manual), in
                                    the file's order. --assume or --withdraw chooses a
                                    hypothesis; otherwise the sources decide, and one with no
                                    source either way is explored both ways: a verdict that
                                    holds one way and fails another is CONDITIONAL. --sources,
                                    --export and --every-end: as with --presence, below.
                                    --json: the checks as JSON, with the keys of the native
                                    sketch's checks.
  keel sketch <file> [--<param> <n>]... [--sources <file>] [--assume <h>]...
                     [--withdraw <h>]... [--max-states <n>] [--json]
                                    Every design of a sketch file against every scenario it
                                    declares, then the minimal designs per fault set and a
                                    counterexample per failing design and property. With a
                                    hypothesis explored both ways: first each verdict over
                                    every way, then each way.
  keel sketch <file> --predictions <file> [--<param> <n>]... [--sources <file>]
                     [--assume <h>]... [--withdraw <h>]... [--max-states <n>]
                                    Compares frozen predictions (keel predictions freeze) with
                                    the verdicts of a sketch file.
  keel sketch replay <sketch> <map> <trace> [--design <code>] [--<param> <n>]...
                     [--faults <list>] [--<flag>]... [--assume <h>]... [--withdraw <h>]...
                     [--max-states <n>] [--json]
                                    Replays traces observed on a program against a sketch
                                    file (docs/trace-format.md). The map says which event each
                                    step of the sketch looks like. Per trace: compatible
                                    (complete, or only a prefix when no end was observed),
                                    incompatible with the first event the model does not
                                    explain, or inconclusive. A hypothesis not assumed is
                                    withdrawn, which allows the most. Without --design, the
                                    design as built. Exit code: 0 if every trace is compatible, 2
                                    otherwise. --json adds a path of the model per trace.
  keel sketch effects <sketch> <links> <effects> [<repository>] [--map <map>] [--json]
                                    Ties what a code base does outside (docs/effects-format.md)
                                    to the steps of a sketch. The effects file is written by a
                                    reader of the code (tools/csharp-effects for C#); the links
                                    file ties each effect to steps, or sets it aside with a
                                    reason. An effect with neither is shown as undecided. With
                                    a repository, reads each quote again at the inventory's
                                    commit. --map adds the events to record at each effect, for
                                    a replay. Exit code: 0 if every effect is decided, 2
                                    otherwise. No verdict changes.
  keel sketch order <effects> [--method <name>] [--all] [--pairs] [--json]
                                    What runs before what among the lasting writes of an
                                    inventory (docs/effects-format.md): the writes of the entry
                                    and their conditions, the windows between two writes with
                                    what can stop the program there, and the orders the reader
                                    does not know; then a line for each other method. --method:
                                    that method, by its name or the end of it. --all: every
                                    method, and the windows that only a retry of a transaction
                                    gives. --pairs: every two writes of each entry, by their
                                    ids. --json: always everything. No sketch is needed, and
                                    no verdict changes.
  keel sketch check <file>          Reads a sketch file (docs/sketch-format.md) and lists
                                    every error with the path of its field, or says how many
                                    designs, kinds of step and hypotheses it has.
  keel sketch --presence [--connections <1|2|3>] [--design <code>] [--faults <list>]
                         [--manual] [--max-states <n>] [--json | --export] [--every-end]
                         [--sources <file>] [--assume <h>] [--withdraw <h>]
                         [--heartbeat-before-close] [--predictions <file>]
                         [--report <file>] [--every-value]
                                    Experiment, presence variant: the decision to show a user
                                    offline reads a connection registry in a cache and writes
                                    a database row. Without --design, every design against
                                    every fault set (none, lapse, crash, both) for converge,
                                    and against a busy status the user sets for manual.
                                    Designs: separate|atomic + loaded|guarded|versioned [+hb] [+rec] [+tomb]
                                    [+excl]; separate+loaded is the design as built.
                                    Hypotheses: heartbeat_write_before_close, a connection's
                                    heartbeat writes its entry before its close handler
                                    starts; heartbeat_before_close, the whole heartbeat is done
                                    before it (it implies the first). --assume or --withdraw
                                    chooses (--heartbeat-before-close assumes the second);
                                    otherwise the sources decide, and one with no source either
                                    way is explored both ways: a verdict that holds one way and
                                    fails another is CONDITIONAL. --sources: a JSON file that
                                    cites the code of each kind of step (step.<kind>) and
                                    what supports (assumes.<h>) or contradicts
                                    (contradicted_by) each hypothesis. --export (with
                                    --design): each counterexample as JSON, its actors and
                                    steps, with the code each step models. --every-end (with
                                    --design): for converge, one counterexample per kind of
                                    wrong end (the row's status against the expected one),
                                    not only the shortest. --predictions: frozen predictions
                                    (keel predictions freeze), compared with the computed
                                    verdicts. --report (without --design): also writes the
                                    run report (JSON, schema 1: keel schema report) to <file>.
                                    --every-value (without --design): also runs the values of
                                    the hypotheses the sources or the command line rule out,
                                    for comparison, after the usual output.
  keel schema report                Prints the JSON schema of the run report.
  keel sketch [--messages <1|2>] [--strict | --rows-settle] [--business-row] [--exhaustive]
              [--updates | --deletes] [--consumers <1|2>] [--keyed-effect] [--db-errors]
              [--state-effect [--versioned-write]] [--requeue <any|head|tail>] [--no-compare]
              [--fix-producer] [--mermaid | --json]
                                    Experiment: synthesis from a sketch of primitives (handler,
                                    database, broker, consumer; no named mechanism). Lists the
                                    minimal designs and recognizes them afterwards. --strict adds
                                    no-ghost and quiescence to the three specified properties,
                                    --rows-settle also asks scanned business rows to end marked;
                                    --exhaustive checks every design without counterexamples.
                                    Variants: --updates (two changes to one business row, and
                                    every-change), --deletes (the second change deletes it),
                                    --consumers 2 (concurrent; adds a unique constraint),
                                    --keyed-effect (the effect written twice counts once),
                                    --db-errors (a transient error on a consumer transaction;
                                    the error handler is a hole), --state-effect (the effect
                                    sets a value; implies --updates; converges),
                                    --versioned-write (adds a write conditional on a newer
                                    version), --requeue head|tail (FIFO broker, scan in
                                    commit order; where a message taken back goes).
                                    --mermaid prints the counterexamples as Markdown with
                                    Mermaid sequence diagrams
  keel ablate (--protocol <id> | --protocol-file <file.json>) [--scenario <name> | --problem <file.json>]
              [--no-pairs] [--json]
                                    Which hypotheses each property needs: every hypothesis
                                    asserted, then each withdrawn on its own, with the
                                    counterexample when one is needed; pairs of
                                    modeled hypotheses too, unless --no-pairs
  keel show <candidate-id> [--scenario <name> | --problem <file.json>]
                                    Verify one synthesized candidate and print its evidence
  keel simulate [--scenario <name> | --problem <file.json>]
               [--workload <preset|file.json>] [--objectives m[:min|max],...]
               [--weights m=w,...] [--sensitivity] [--include <catalog-id>]... [--json]
                                    Simulate the admissible designs and compare them (Pareto)
  keel bundle [--scenario <name> | --problem <file.json>] [simulate options] [--no-workload]
                                    Run synthesis (and simulation) and print the JSON bundle
  keel adr <bundle.json>             Render a bundle as a Markdown ADR
  keel reproduce <bundle.json | report.json>
                                    Re-run an exported bundle or comparison; check it is identical
  keel serve [--addr 127.0.0.1:8080] [--data <dir>] [--jobs <n>] [--dossiers <dir>]
                                    Start the local web UI and HTTP API. --dossiers: serve
                                    the dossiers of <dir> (each a directory with a
                                    dossier.json) under /api/dossiers, read-only
  keel mcp                           Serve the Model Context Protocol on stdin/stdout
                                    (tools for Claude and other MCP clients)
  keel workload <preset>             Print a workload preset as JSON (a template)
  keel catalog                       List reference protocols
  keel scenario <name>               Print a scenario problem as JSON (a template)
  keel help

Exit code: 0 if at least one candidate is verified, 2 if none is, 1 on input errors.
Scenarios: db-first, event-first, broker-only-db-first (no valid solution), ordered-db-first,
           ordered-idempotent, converging-idempotent (one step), journal,
           journal-db-first, two-aggregates.
Workload presets: outage-benchmark, saturated, order-confirmation.";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("verify") => verify(&args[1..]),
        Some("synthesize") => synthesize(&args[1..]),
        Some("show") => show(&args[1..]),
        Some("repair") => repair(&args[1..]),
        Some("migrate") => migrate(&args[1..]),
        Some("unknowns") => unknowns(&args[1..]),
        Some("ablate") => ablate(&args[1..]),
        Some("sketch") if args.get(1).map(String::as_str) == Some("check") => {
            sketch_check(&args[2..])
        }
        Some("sketch") if args.get(1).map(String::as_str) == Some("replay") => {
            sketch_replay(&args[2..])
        }
        Some("sketch") if args.get(1).map(String::as_str) == Some("effects") => {
            sketch_effects(&args[2..])
        }
        Some("sketch") if args.get(1).map(String::as_str) == Some("order") => {
            sketch_order(&args[2..])
        }
        Some("sketch") if args.get(1).is_some_and(|a| a.ends_with(".json")) => {
            sketch_file_run(&args[1..])
        }
        Some("sketch") if args[1..].iter().any(|a| a == "--saga") => sketch_saga(&args[1..]),
        Some("sketch") if args[1..].iter().any(|a| a == "--presence") => {
            sketch_presence(&args[1..])
        }
        Some("sketch") => sketch(&args[1..]),
        Some("predictions") => predictions(&args[1..]),
        Some("sources") => sources(&args[1..]),
        Some("schema") => match args.get(1).map(String::as_str) {
            Some("report") if args.len() == 2 => {
                print!("{}", keel::sketch_report::SCHEMA_JSON);
                ExitCode::SUCCESS
            }
            _ => {
                eprintln!("usage: keel schema report\n\n{USAGE}");
                ExitCode::from(1)
            }
        },
        Some("simulate") => simulate(&args[1..]),
        Some("reproduce") => reproduce(&args[1..]),
        Some("serve") => serve(&args[1..]),
        Some("mcp") => match args.get(1) {
            None => keel::mcp::serve_stdio(),
            Some(other) => {
                eprintln!("unknown option '{other}': `keel mcp` takes no options\n\n{USAGE}");
                ExitCode::from(1)
            }
        },
        Some("bundle") => make_bundle(&args[1..]),
        Some("adr") => adr(&args[1..]),
        Some("workload") => match args.get(1).and_then(|n| keel::sim::config::preset(n)) {
            Some(w) => {
                println!("{}", serde_json::to_string_pretty(&w).unwrap());
                ExitCode::SUCCESS
            }
            None => {
                eprintln!(
                    "unknown preset; available: {}",
                    keel::sim::config::PRESETS.join(", ")
                );
                ExitCode::from(1)
            }
        },
        Some("catalog") => {
            for p in catalog::all() {
                println!("{:<30} {}", p.id, p.name);
                println!("{:<30} {}", "", p.signature());
            }
            ExitCode::SUCCESS
        }
        Some("scenario") => match args.get(1).and_then(|n| catalog::scenario(n)) {
            Some(p) => {
                println!("{}", serde_json::to_string_pretty(&p).unwrap());
                ExitCode::SUCCESS
            }
            None => {
                eprintln!(
                    "unknown scenario; available: {}",
                    catalog::SCENARIOS.join(", ")
                );
                ExitCode::from(1)
            }
        },
        Some("help") | Some("--help") | Some("-h") | None => {
            println!("{USAGE}");
            ExitCode::SUCCESS
        }
        Some(other) => {
            eprintln!("unknown command '{other}'\n\n{USAGE}");
            ExitCode::from(1)
        }
    }
}

fn verify(args: &[String]) -> ExitCode {
    let mut problem: Option<Problem> = None;
    let mut ids: Vec<String> = Vec::new();
    let mut files: Vec<keel::protocol::Protocol> = Vec::new();
    let mut json = false;
    let mut traces = true;
    let mut assumptions = false;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--scenario" => {
                let name = it.next().map(String::as_str).unwrap_or("");
                match catalog::scenario(name) {
                    Some(p) => problem = Some(p),
                    None => {
                        eprintln!(
                            "unknown scenario '{name}'; available: {}",
                            catalog::SCENARIOS.join(", ")
                        );
                        return ExitCode::from(1);
                    }
                }
            }
            "--problem" => {
                let path = it.next().map(String::as_str).unwrap_or("");
                let text = match std::fs::read_to_string(path) {
                    Ok(t) => t,
                    Err(e) => {
                        eprintln!("cannot read {path}: {e}");
                        return ExitCode::from(1);
                    }
                };
                match serde_json::from_str::<Problem>(&text) {
                    Ok(p) => problem = Some(p),
                    Err(e) => {
                        eprintln!("invalid problem JSON in {path}: {e}");
                        return ExitCode::from(1);
                    }
                }
            }
            "--protocol" => ids.push(it.next().cloned().unwrap_or_default()),
            "--protocol-file" => {
                let path = it.next().map(String::as_str).unwrap_or("");
                match load_design("--protocol-file", path) {
                    Ok(p) => files.push(p),
                    Err(e) => {
                        eprintln!("{e}");
                        return ExitCode::from(1);
                    }
                }
            }
            "--json" => json = true,
            "--no-traces" => traces = false,
            "--assumptions" => assumptions = true,
            other => {
                eprintln!("unknown option '{other}'\n\n{USAGE}");
                return ExitCode::from(1);
            }
        }
    }
    let problem = problem.unwrap_or_else(catalog::db_first_problem);
    if let Err(errors) = problem.validate() {
        eprintln!("invalid problem:");
        for e in errors {
            eprintln!("  - {e}");
        }
        return ExitCode::from(1);
    }
    let protocols = if ids.is_empty() && files.is_empty() {
        catalog::all()
    } else {
        let mut v = files;
        for id in &ids {
            match catalog::get(id) {
                Some(p) => v.push(p),
                None => {
                    eprintln!("unknown protocol '{id}' (see `keel catalog`)");
                    return ExitCode::from(1);
                }
            }
        }
        v
    };

    let started = Instant::now();
    let judgements: Vec<keel::ablation::Judgement> = protocols
        .iter()
        .map(|d| keel::ablation::judge(&problem, d))
        .collect();
    let elapsed = started.elapsed();

    if json {
        println!("{}", serde_json::to_string_pretty(&judgements).unwrap());
    } else {
        for (i, j) in judgements.iter().enumerate() {
            if i > 0 {
                println!("\n{}\n", "-".repeat(78));
            }
            print!("{}", keel::ablation::render_judgement(j, traces));
            if let Some(e) = keel::evidence::summarize(&problem, &protocols[i]) {
                let mut out = String::new();
                report::write_evidence(&mut out, &e);
                print!("{out}");
            }
            if assumptions {
                println!("\nModelling assumptions:");
                for a in &j.assumptions {
                    println!("  - {a}");
                }
            }
        }
        let runs: usize = judgements.iter().map(|j| j.ablation.runs.len() + 1).sum();
        println!(
            "\nVerified {} design(s) in {runs} runs, {:.0} ms (wall clock, not part of the reproducible result).",
            judgements.len(),
            elapsed.as_secs_f64() * 1000.0
        );
    }
    if judgements
        .iter()
        .any(|j| matches!(j.verdict, Verdict::Verified | Verdict::Conditional))
    {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(2)
    }
}

/// Parses --scenario / --problem; returns remaining args.
fn load_problem(args: &[String]) -> Result<(Problem, Vec<String>), ExitCode> {
    let mut problem = None;
    let mut rest = Vec::new();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--scenario" => {
                let name = it.next().map(String::as_str).unwrap_or("");
                match catalog::scenario(name) {
                    Some(p) => problem = Some(p),
                    None => {
                        eprintln!(
                            "unknown scenario '{name}'; available: {}",
                            catalog::SCENARIOS.join(", ")
                        );
                        return Err(ExitCode::from(1));
                    }
                }
            }
            "--problem" => {
                let path = it.next().map(String::as_str).unwrap_or("");
                let text = std::fs::read_to_string(path).map_err(|e| {
                    eprintln!("cannot read {path}: {e}");
                    ExitCode::from(1)
                })?;
                problem = Some(serde_json::from_str::<Problem>(&text).map_err(|e| {
                    eprintln!("invalid problem JSON in {path}: {e}");
                    ExitCode::from(1)
                })?);
            }
            _ => rest.push(a.clone()),
        }
    }
    let problem = problem.unwrap_or_else(catalog::db_first_problem);
    if let Err(errors) = problem.validate() {
        eprintln!("invalid problem:");
        for e in errors {
            eprintln!("  - {e}");
        }
        return Err(ExitCode::from(1));
    }
    Ok((problem, rest))
}

fn synthesize(args: &[String]) -> ExitCode {
    let (mut problem, rest) = match load_problem(args) {
        Ok(x) => x,
        Err(c) => return c,
    };
    let (mut json, mut traces, mut assumptions, mut all) = (false, false, false, false);
    let mut it = rest.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--json" => json = true,
            "--traces" => traces = true,
            "--assumptions" => assumptions = true,
            "--all" => all = true,
            "--max-steps" => match it.next().and_then(|v| v.parse().ok()) {
                Some(n) => problem.limits.max_steps = n,
                None => {
                    eprintln!("--max-steps needs a number");
                    return ExitCode::from(1);
                }
            },
            other => {
                eprintln!("unknown option '{other}'\n\n{USAGE}");
                return ExitCode::from(1);
            }
        }
    }
    if let Err(errors) = problem.validate() {
        for e in errors {
            eprintln!("invalid problem: {e}");
        }
        return ExitCode::from(1);
    }
    let started = Instant::now();
    let r = keel::engine::synthesize(&problem);
    let elapsed = started.elapsed();
    if json {
        println!("{}", serde_json::to_string_pretty(&r).unwrap());
    } else {
        print!(
            "{}",
            report::render_synthesis(
                &r,
                &report::TextOptions {
                    traces,
                    assumptions
                }
            )
        );
        if all {
            println!("\nAll candidates:");
            for c in &r.candidates {
                println!(
                    "  {:<52} {:<24} {:<22} {}",
                    c.id,
                    c.verdict.label(),
                    c.violated.join(","),
                    c.equivalent_to
                        .as_deref()
                        .map(|e| format!("≡ {e}"))
                        .unwrap_or_default()
                );
            }
        }
        println!(
            "\nSynthesis took {:.2} s (wall clock, not part of the reproducible result).",
            elapsed.as_secs_f64()
        );
    }
    if r.counts.verified > 0 {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(2)
    }
}

fn show(args: &[String]) -> ExitCode {
    let (problem, rest) = match load_problem(args) {
        Ok(x) => x,
        Err(c) => return c,
    };
    let Some(id) = rest.first() else {
        eprintln!("usage: keel show <candidate-id> [--scenario <name>]");
        return ExitCode::from(1);
    };
    let Some(proto) = keel::engine::find_candidate(&problem, id).or_else(|| catalog::get(id))
    else {
        eprintln!("no candidate '{id}' in the synthesis space or catalog");
        return ExitCode::from(1);
    };
    let r = keel::verify::verify(&problem, &proto);
    let rec = keel::recognize::recognize(&proto);
    println!("Recognized : {}", rec.label());
    if !rec.tactics.is_empty() {
        println!("Tactics    : {}", rec.tactics.join("; "));
    }
    print!(
        "{}",
        report::render_candidate(
            &r,
            &report::TextOptions {
                traces: true,
                assumptions: true
            }
        )
    );
    ExitCode::SUCCESS
}

fn simulate(args: &[String]) -> ExitCode {
    let (req, json) = match comparison_args(args, &[]) {
        Ok((r, json, _)) => (r, json),
        Err(c) => return c,
    };
    let started = Instant::now();
    match keel::compare::compare(&req) {
        Ok(r) => {
            if json {
                println!("{}", serde_json::to_string_pretty(&r).unwrap());
            } else {
                print!("{}", report::render_comparison(&r));
                println!(
                    "\nComparison took {:.2} s (wall clock, not part of the reproducible result).",
                    started.elapsed().as_secs_f64()
                );
            }
            if r.designs.is_empty() {
                ExitCode::from(2)
            } else {
                ExitCode::SUCCESS
            }
        }
        Err(errors) => {
            for e in errors {
                eprintln!("invalid input: {e}");
            }
            ExitCode::from(1)
        }
    }
}

/// Parses the problem, workload and comparison options shared by `simulate` and `bundle`.
/// Flags listed in `extra` are returned instead of rejected.
fn comparison_args(
    args: &[String],
    extra: &[&str],
) -> Result<(keel::compare::ComparisonRequest, bool, Vec<String>), ExitCode> {
    let (problem, rest) = load_problem(args)?;
    let mut flags = Vec::new();
    let mut req = keel::compare::ComparisonRequest {
        problem,
        workload: keel::sim::config::outage_benchmark(),
        objectives: Vec::new(),
        weights: Vec::new(),
        workload_sensitivity: false,
        extra_protocols: Vec::new(),
    };
    let mut json = false;
    let mut it = rest.iter();
    while let Some(a) = it.next() {
        let mut value = || it.next().cloned().unwrap_or_default();
        match a.as_str() {
            "--workload" => {
                let v = value();
                match keel::sim::config::preset(&v) {
                    Some(w) => req.workload = w,
                    None => match std::fs::read_to_string(&v)
                        .map_err(|e| e.to_string())
                        .and_then(|t| serde_json::from_str(&t).map_err(|e| e.to_string()))
                    {
                        Ok(w) => req.workload = w,
                        Err(e) => {
                            eprintln!(
                                "'{v}' is neither a preset ({}) nor a readable workload file: {e}",
                                keel::sim::config::PRESETS.join(", ")
                            );
                            return Err(ExitCode::from(1));
                        }
                    },
                }
            }
            "--objectives" => req.objectives = value().split(',').map(String::from).collect(),
            "--weights" => {
                for pair in value().split(',') {
                    match pair
                        .split_once('=')
                        .and_then(|(m, w)| w.parse::<f64>().ok().map(|w| (m.to_string(), w)))
                    {
                        Some(p) => req.weights.push(p),
                        None => {
                            eprintln!("weights must look like metric=number,metric=number");
                            return Err(ExitCode::from(1));
                        }
                    }
                }
            }
            "--sensitivity" => req.workload_sensitivity = true,
            "--include" => req.extra_protocols.push(value()),
            "--json" => json = true,
            other if extra.contains(&other) => flags.push(other.to_string()),
            other => {
                eprintln!("unknown option '{other}'\n\n{USAGE}");
                return Err(ExitCode::from(1));
            }
        }
    }
    Ok((req, json, flags))
}

fn serve(args: &[String]) -> ExitCode {
    let mut cfg = keel::server::Config::default();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let v = it.next().cloned().unwrap_or_default();
        match a.as_str() {
            "--addr" => cfg.addr = v,
            "--data" => cfg.data_dir = v.into(),
            "--dossiers" => cfg.dossiers = Some(v.into()),
            "--jobs" => match v.parse() {
                Ok(n) if n >= 1 => cfg.jobs = n,
                _ => {
                    eprintln!("--jobs needs a positive number");
                    return ExitCode::from(1);
                }
            },
            other => {
                eprintln!("unknown option '{other}'\n\n{USAGE}");
                return ExitCode::from(1);
            }
        }
    }
    let data = cfg.data_dir.display().to_string();
    match keel::server::start(cfg) {
        Ok(h) => {
            println!(
                "Keel {} listening on {} (runs stored in {data})",
                keel::ENGINE_VERSION,
                h.url()
            );
            loop {
                std::thread::park();
            }
        }
        Err(e) => {
            eprintln!("{e}");
            ExitCode::from(1)
        }
    }
}

fn make_bundle(args: &[String]) -> ExitCode {
    let (req, _, flags) = match comparison_args(args, &["--no-workload"]) {
        Ok(x) => x,
        Err(c) => return c,
    };
    let request = keel::bundle::RunRequest {
        problem: req.problem,
        workload: (!flags.iter().any(|f| f == "--no-workload")).then_some(req.workload),
        objectives: req.objectives,
        weights: req.weights,
        workload_sensitivity: req.workload_sensitivity,
        include: req.extra_protocols,
    };
    if let Err(errors) = request.validate() {
        for e in errors {
            eprintln!("invalid input: {e}");
        }
        return ExitCode::from(1);
    }
    let results = keel::bundle::execute(&request, &keel::control::Control::default());
    let run = keel::bundle::Run {
        id: format!("cli-{}", request.input_hash()),
        engine_version: keel::ENGINE_VERSION.into(),
        input_hash: request.input_hash(),
        created_at_unix_s: 0,
        status: keel::bundle::Status::Completed,
        error: None,
        request,
        results,
        decisions: Vec::new(),
        elapsed_ms: None,
        reproduction: None,
    };
    println!(
        "{}",
        serde_json::to_string_pretty(&keel::bundle::bundle(&run)).unwrap()
    );
    ExitCode::SUCCESS
}

fn read_bundle(path: &str) -> Result<keel::bundle::Bundle, ExitCode> {
    let text = std::fs::read_to_string(path).map_err(|e| {
        eprintln!("cannot read {path}: {e}");
        ExitCode::from(1)
    })?;
    serde_json::from_str(&text).map_err(|e| {
        eprintln!("{path} is not a valid Keel bundle: {e}");
        ExitCode::from(1)
    })
}

fn adr(args: &[String]) -> ExitCode {
    let Some(path) = args.first() else {
        eprintln!("usage: keel adr <bundle.json>");
        return ExitCode::from(1);
    };
    match read_bundle(path) {
        Ok(b) => {
            print!("{}", keel::bundle::render_adr(&b));
            ExitCode::SUCCESS
        }
        Err(c) => c,
    }
}

fn reproduce_bundle(path: &str) -> ExitCode {
    let b = match read_bundle(path) {
        Ok(b) => b,
        Err(c) => return c,
    };
    if b.engine_version != keel::ENGINE_VERSION {
        eprintln!(
            "bundle was produced by {}, this is {}: results are only reproducible with the same engine version",
            b.engine_version,
            keel::ENGINE_VERSION
        );
        return ExitCode::from(1);
    }
    if b.request.input_hash() != b.input_hash {
        println!("NOT reproduced: the bundle's request does not match its input hash (edited?).");
        return ExitCode::from(2);
    }
    let fresh = keel::bundle::execute(&b.request, &keel::control::Control::default());
    let diffs = keel::bundle::reproduction_differences(&b.results, &fresh);
    if diffs.is_empty() {
        println!(
            "Reproduced: the re-run is identical to {path} (input hash {}).",
            b.input_hash
        );
        ExitCode::SUCCESS
    } else {
        println!("NOT reproduced: the re-run differs from {path} at:");
        for d in diffs {
            println!("  {d}");
        }
        ExitCode::from(2)
    }
}

fn reproduce(args: &[String]) -> ExitCode {
    if let Some(path) = args.first() {
        let is_bundle = std::fs::read_to_string(path)
            .ok()
            .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
            .is_some_and(|v| v.get("bundle_schema").is_some());
        if is_bundle {
            return reproduce_bundle(path);
        }
    }
    let Some(path) = args.first() else {
        eprintln!("usage: keel reproduce <report.json>");
        return ExitCode::from(1);
    };
    let text = match std::fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) => {
            eprintln!("cannot read {path}: {e}");
            return ExitCode::from(1);
        }
    };
    let value: serde_json::Value = match serde_json::from_str(&text) {
        Ok(v) => v,
        Err(e) => {
            eprintln!("invalid JSON: {e}");
            return ExitCode::from(1);
        }
    };
    if value["engine_version"] != keel::ENGINE_VERSION {
        eprintln!(
            "report was produced by {}, this is {}: results are only reproducible with the same engine version",
            value["engine_version"],
            keel::ENGINE_VERSION
        );
        return ExitCode::from(1);
    }
    let req: keel::compare::ComparisonRequest =
        match serde_json::from_value(value["request"].clone()) {
            Ok(r) => r,
            Err(e) => {
                eprintln!("report has no valid request: {e}");
                return ExitCode::from(1);
            }
        };
    match keel::compare::compare(&req) {
        Ok(r) => {
            let again = serde_json::to_value(&r).unwrap();
            if again == value {
                println!(
                    "Reproduced: the re-run is identical to {path} ({} designs).",
                    r.designs.len()
                );
                ExitCode::SUCCESS
            } else {
                println!("NOT reproduced: the re-run differs from {path}.");
                ExitCode::from(2)
            }
        }
        Err(errors) => {
            for e in errors {
                eprintln!("invalid input: {e}");
            }
            ExitCode::from(1)
        }
    }
}

fn read_json<T: serde::de::DeserializeOwned>(path: &str, what: &str) -> Result<T, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("cannot read {path}: {e}"))?;
    serde_json::from_str(&text).map_err(|e| format!("invalid {what} JSON in {path}: {e}"))
}

fn repair(args: &[String]) -> ExitCode {
    let mut problem: Option<Problem> = None;
    let mut current: Option<keel::protocol::Protocol> = None;
    let mut slack = 0usize;
    let mut json = false;
    let mut it = args.iter();
    let fail = |msg: String| {
        eprintln!("{msg}");
        ExitCode::from(1)
    };
    while let Some(a) = it.next() {
        let value = it.clone().next().map(String::as_str).unwrap_or("");
        match a.as_str() {
            "--scenario" => {
                it.next();
                match catalog::scenario(value) {
                    Some(p) => problem = Some(p),
                    None => {
                        return fail(format!(
                            "unknown scenario '{value}'; available: {}",
                            catalog::SCENARIOS.join(", ")
                        ));
                    }
                }
            }
            "--problem" => {
                it.next();
                match read_json::<Problem>(value, "problem") {
                    Ok(p) => problem = Some(p),
                    Err(e) => return fail(e),
                }
            }
            "--protocol" => {
                it.next();
                match catalog::get(value) {
                    Some(p) => current = Some(p),
                    None => {
                        return fail(format!("unknown protocol '{value}' (see `keel catalog`)"));
                    }
                }
            }
            "--protocol-file" => {
                it.next();
                match load_design("--protocol-file", value) {
                    Ok(p) => current = Some(p),
                    Err(e) => return fail(e),
                }
            }
            "--slack" => {
                it.next();
                match value.parse() {
                    Ok(n) => slack = n,
                    Err(_) => return fail(format!("--slack expects a number, got '{value}'")),
                }
            }
            "--json" => json = true,
            other => return fail(format!("unknown option '{other}'\n\n{USAGE}")),
        }
    }
    let Some(current) = current else {
        return fail(format!(
            "repair needs the current design: --protocol <id> or --protocol-file <file.json>\n\n{USAGE}"
        ));
    };
    let problem = problem.unwrap_or_else(catalog::db_first_problem);
    if let Err(errors) = problem.validate() {
        return fail(format!("invalid problem:\n  - {}", errors.join("\n  - ")));
    }
    let report = keel::repair::repair(&problem, &current, slack);
    if json {
        println!("{}", serde_json::to_string_pretty(&report).unwrap());
    } else {
        print!("{}", keel::repair::render_text(&report));
    }
    match report.outcome {
        keel::repair::RepairOutcome::AlreadyVerified
        | keel::repair::RepairOutcome::VerifiedRepair => ExitCode::SUCCESS,
        _ => ExitCode::from(2),
    }
}

/// A design given by catalog id (`--protocol`, `--to`) or by file (`--protocol-file`, `--to-file`).
fn load_design(option: &str, value: &str) -> Result<keel::protocol::Protocol, String> {
    if option.ends_with("-file") {
        // As keel_verify reads it: id, name and description may be omitted.
        read_json::<serde_json::Value>(value, "protocol")
            .and_then(|mut v| {
                if let Some(o) = v.as_object_mut() {
                    let id = o
                        .entry("id")
                        .or_insert_with(|| serde_json::json!("custom"))
                        .clone();
                    o.entry("name").or_insert(id);
                    o.entry("description")
                        .or_insert_with(|| serde_json::json!(""));
                }
                serde_json::from_value::<keel::protocol::Protocol>(v)
                    .map_err(|e| format!("invalid protocol JSON in {value}: {e}"))
            })
            .and_then(|p| {
                p.validate()
                    .map(|_| p)
                    .map_err(|e| format!("invalid protocol in {value}: {e}"))
            })
    } else {
        catalog::get(value)
            .ok_or_else(|| format!("unknown protocol '{value}' (see `keel catalog`)"))
    }
}

fn migrate(args: &[String]) -> ExitCode {
    use keel::migrate::MigrationOutcome;
    let mut problem: Option<Problem> = None;
    let mut from: Option<keel::protocol::Protocol> = None;
    let mut to: Option<(keel::protocol::Protocol, String)> = None;
    let mut order: Option<Vec<usize>> = None;
    let mut json = false;
    let fail = |msg: String| {
        eprintln!("{msg}");
        ExitCode::from(1)
    };
    let mut it = args.iter();
    while let Some(a) = it.next() {
        if a == "--json" {
            json = true;
            continue;
        }
        let Some(value) = it.next() else {
            return fail(format!("{a} expects a value\n\n{USAGE}"));
        };
        match a.as_str() {
            "--scenario" => match catalog::scenario(value) {
                Some(p) => problem = Some(p),
                None => {
                    return fail(format!(
                        "unknown scenario '{value}'; available: {}",
                        catalog::SCENARIOS.join(", ")
                    ));
                }
            },
            "--problem" => match read_json::<Problem>(value, "problem") {
                Ok(p) => problem = Some(p),
                Err(e) => return fail(e),
            },
            "--protocol" | "--protocol-file" => match load_design(a, value) {
                Ok(p) => from = Some(p),
                Err(e) => return fail(e),
            },
            "--to" | "--to-file" => match load_design(a, value) {
                Ok(p) => to = Some((p, format!("given with {a} {value}"))),
                Err(e) => return fail(e),
            },
            "--order" => match value
                .split(',')
                .map(|x| x.trim().parse::<usize>())
                .collect::<Result<Vec<_>, _>>()
            {
                Ok(o) => order = Some(o),
                Err(_) => {
                    return fail(format!(
                        "--order expects change numbers such as 2,1,3, got '{value}'"
                    ));
                }
            },
            other => return fail(format!("unknown option '{other}'\n\n{USAGE}")),
        }
    }
    let Some(from) = from else {
        return fail(format!(
            "migrate needs the current design: --protocol <id> or --protocol-file <file.json>\n\n{USAGE}"
        ));
    };
    let problem = problem.unwrap_or_else(catalog::db_first_problem);
    if let Err(errors) = problem.validate() {
        return fail(format!("invalid problem:\n  - {}", errors.join("\n  - ")));
    }
    let (to, source) = match to {
        Some(t) => t,
        None => match keel::migrate::closest_repair(&problem, &from, &Default::default()) {
            Ok((t, note)) => (t, format!("{note}, choose another with --to-file")),
            Err(e) => return fail(format!("{e}: give the target with --to or --to-file")),
        },
    };
    let report = match keel::migrate::migrate(&problem, &from, &to, &source, order.as_deref()) {
        Ok(r) => r,
        Err(e) => return fail(e),
    };
    if json {
        println!("{}", serde_json::to_string_pretty(&report).unwrap());
    } else {
        print!("{}", keel::migrate::render_text(&report));
    }
    match report.outcome {
        MigrationOutcome::NothingToMigrate
        | MigrationOutcome::SafeOrder
        | MigrationOutcome::GivenOrderSafe => ExitCode::SUCCESS,
        MigrationOutcome::OnlyWithRegressions | MigrationOutcome::GivenOrderRejected => {
            ExitCode::from(2)
        }
    }
}

fn ablate(args: &[String]) -> ExitCode {
    let (problem, rest) = match load_problem(args) {
        Ok(x) => x,
        Err(c) => return c,
    };
    let fail = |msg: String| {
        eprintln!("{msg}");
        ExitCode::from(1)
    };
    let mut design = None;
    let (mut json, mut pairs) = (false, true);
    let mut it = rest.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--json" => json = true,
            "--no-pairs" => pairs = false,
            "--protocol" | "--protocol-file" => {
                let Some(value) = it.next() else {
                    return fail(format!("{a} expects a value\n\n{USAGE}"));
                };
                match load_design(a, value) {
                    Ok(p) => design = Some(p),
                    Err(e) => return fail(e),
                }
            }
            other => return fail(format!("unknown option '{other}'\n\n{USAGE}")),
        }
    }
    let Some(design) = design else {
        return fail(format!(
            "ablate needs the design: --protocol <id> or --protocol-file <file.json>\n\n{USAGE}"
        ));
    };
    let r = keel::ablation::ablate(&problem, &design, pairs);
    if json {
        println!("{}", serde_json::to_string_pretty(&r).unwrap());
    } else {
        print!("{}", keel::ablation::render_text(&r));
    }
    ExitCode::SUCCESS
}

/// `keel sketch check <file>`: the errors of a sketch file, or its size.
fn sketch_check(args: &[String]) -> ExitCode {
    let [file] = args else {
        eprintln!("keel sketch check takes one file\n\n{USAGE}");
        return ExitCode::from(1);
    };
    match keel::sketch_file::load(file) {
        Ok(sk) => {
            println!(
                "{file}: ok ({} designs, {} kinds of step, {} hypotheses)",
                sk.designs().len(),
                sk.kinds().len(),
                sk.hypotheses().len()
            );
            ExitCode::SUCCESS
        }
        Err(errs) => {
            for e in errs {
                println!("{file}: {e}");
            }
            ExitCode::from(1)
        }
    }
}

/// The options of the commands that run a sketch file.
struct SketchOptions {
    design: Option<String>,
    json: bool,
    params: Vec<(String, usize)>,
    faults: Vec<String>,
    flags: Vec<String>,
    assume: Vec<String>,
    withdraw: Vec<String>,
    max_states: Option<usize>,
    // Of `keel sketch <file>` only.
    sources: Option<String>,
    predictions: Option<String>,
    export: bool,
    every_end: bool,
}

impl SketchOptions {
    fn config(
        &self,
        sk: &keel::sketch_file::Sketch,
    ) -> Result<keel::sketch_interp::RunConfig, String> {
        keel::sketch_interp::config(
            sk,
            &self.params,
            &self.faults,
            &self.flags,
            &self.assume,
            &self.withdraw,
            self.max_states,
        )
    }
}

/// Reads the options of `keel sketch <file>` (`checks`) and `keel sketch replay`. The names
/// of the sizes and of the optional actors come from the sketch.
fn sketch_options(
    sk: &keel::sketch_file::Sketch,
    args: &[String],
    command: &str,
    checks: bool,
) -> Result<SketchOptions, String> {
    let param_names: Vec<String> = sk.params().iter().map(|p| p.name.clone()).collect();
    let flag_names: Vec<String> = sk.actor_flags().iter().map(|f| f.to_string()).collect();
    let (mut design, mut json, mut max_states) = (None, false, None);
    let (mut params, mut faults, mut flags) = (Vec::new(), Vec::new(), Vec::new());
    let (mut assume, mut withdraw) = (Vec::new(), Vec::new());
    let (mut sources, mut predictions) = (None, None);
    let (mut export, mut every_end) = (false, false);
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let name = a.strip_prefix("--").unwrap_or("");
        match a.as_str() {
            "--json" => json = true,
            "--export" if checks => export = true,
            "--every-end" if checks => every_end = true,
            "--sources" | "--predictions" if checks => {
                let Some(v) = it.next() else {
                    return Err(format!("{a} expects a file"));
                };
                let file = if a == "--sources" {
                    &mut sources
                } else {
                    &mut predictions
                };
                *file = Some(v.clone());
            }
            "--design" | "--faults" | "--assume" | "--withdraw" | "--max-states" => {
                let Some(v) = it.next() else {
                    return Err(format!("{a} expects a value"));
                };
                match a.as_str() {
                    "--design" => design = Some(v.clone()),
                    "--faults" => faults.extend(v.split(',').map(str::to_string)),
                    "--assume" => assume.push(v.clone()),
                    "--withdraw" => withdraw.push(v.clone()),
                    _ => match v.parse::<usize>() {
                        Ok(n) if n > 0 => max_states = Some(n),
                        _ => return Err("--max-states expects a positive number".into()),
                    },
                }
            }
            _ if param_names.iter().any(|p| p == name) => {
                match it.next().map(|v| v.parse::<usize>()) {
                    Some(Ok(n)) => params.push((name.to_string(), n)),
                    _ => return Err(format!("{a} expects a number")),
                }
            }
            _ if flag_names.iter().any(|f| f == name) => flags.push(name.to_string()),
            _ => return Err(format!("unknown option '{a}' for {command}")),
        }
    }
    Ok(SketchOptions {
        design,
        json,
        params,
        faults,
        flags,
        assume,
        withdraw,
        max_states,
        sources,
        predictions,
        export,
        every_end,
    })
}

/// The design a code names.
fn design_of(
    sk: &keel::sketch_file::Sketch,
    code: &str,
) -> Result<keel::sketch_file::Design, String> {
    sk.parse_code(code).ok_or_else(|| {
        let codes: Vec<String> = sk.designs().iter().map(|d| sk.code(d)).collect();
        let shown = if codes.len() > 12 {
            format!("{}, ...", codes[..12].join(", "))
        } else {
            codes.join(", ")
        };
        format!(
            "unknown design '{code}': {} designs, such as {shown}",
            codes.len()
        )
    })
}

/// `keel sketch replay <sketch> <map> <trace> ...`: do the traces of a program have a path
/// in the model?
fn sketch_replay(args: &[String]) -> ExitCode {
    use keel::sketch_replay::{TraceFile, model, render, report};
    let fail = |msg: String| {
        eprintln!("{msg}\n\n{USAGE}");
        ExitCode::from(1)
    };
    let [sketch, map, trace, options @ ..] = args else {
        return fail("keel sketch replay takes a sketch, a map and a trace file".into());
    };
    let read = |file: &String| {
        std::fs::read_to_string(file).map_err(|e| eprintln!("cannot read {file}: {e}"))
    };
    let (Ok(sketch_text), Ok(map_text), Ok(trace_text)) = (read(sketch), read(map), read(trace))
    else {
        return ExitCode::from(1);
    };
    let m = match model(&sketch_text, &map_text) {
        Ok(m) => m,
        Err(errs) => {
            for e in errs {
                let of_map = e.path == "map" || e.path.starts_with("map.");
                eprintln!("{}: {e}", if of_map { map } else { sketch });
            }
            return ExitCode::from(1);
        }
    };
    let traces = match TraceFile::parse(&trace_text) {
        Ok(t) => t,
        Err(e) => {
            eprintln!("{trace}: {e}");
            return ExitCode::from(1);
        }
    };
    let o = match sketch_options(&m.sketch, options, "keel sketch replay", false) {
        Ok(o) => o,
        Err(e) => return fail(e),
    };
    // Designs come with the one as built first.
    let design = match &o.design {
        Some(code) => design_of(&m.sketch, code),
        None => Ok(m.sketch.designs().remove(0)),
    };
    let d = match design {
        Ok(d) => d,
        Err(e) => return fail(e),
    };
    let cfg = match o.config(&m.sketch) {
        Ok(c) => c,
        Err(e) => return fail(e),
    };
    let r = match report(&m, &d, &cfg, &traces) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("{sketch}: {e}");
            return ExitCode::from(1);
        }
    };
    if o.json {
        println!("{}", serde_json::to_string_pretty(&r).unwrap());
    } else {
        print!("{}", render(&r));
    }
    if r.incompatible + r.inconclusive == 0 {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(2)
    }
}

/// `keel sketch order <effects> [--method <name>] [--all] [--pairs] [--json]`: the order and the conditions of the
/// lasting writes. Exit code 0, or 1 on an input error: a window is not a defect.
fn sketch_order(args: &[String]) -> ExitCode {
    use keel::effect_order::{Before, Orders, render};
    let (mut options, mut files, mut method) = (Vec::new(), Vec::new(), None);
    let mut wrong = None;
    let mut rest = args.iter();
    while let Some(a) = rest.next() {
        match a.as_str() {
            "--method" => match rest.next().filter(|n| !n.starts_with("--")) {
                Some(name) => method = Some(name),
                None => wrong = Some("--method takes the name of a method".to_string()),
            },
            "--all" | "--pairs" | "--json" => options.push(a.as_str()),
            o if o.starts_with("--") => wrong = Some(format!("unknown option {o}")),
            _ => files.push(a),
        }
    }
    let has = |option: &str| options.contains(&option);
    if has("--json") && (has("--all") || method.is_some()) {
        wrong = Some("--json always gives everything: --all and --method are for the text".into());
    }
    let ([file], None) = (&files[..], &wrong) else {
        let wrong = wrong.unwrap_or_else(|| "keel sketch order takes an inventory".into());
        eprintln!("{wrong}\n\n{USAGE}");
        return ExitCode::from(1);
    };
    let text = match std::fs::read_to_string(file) {
        Ok(t) => t,
        Err(e) => {
            eprintln!("cannot read {file}: {e}");
            return ExitCode::from(1);
        }
    };
    let inventory = match keel::effects::Inventory::parse(&text) {
        Ok(i) => i,
        Err(e) => {
            eprintln!("{file}: {e}");
            return ExitCode::from(1);
        }
    };
    let orders = match Orders::new(&inventory) {
        Ok(o) => o,
        Err(e) => {
            eprintln!("{file}: {e}");
            return ExitCode::from(1);
        }
    };
    let pairs = has("--pairs").then(|| orders.all_pairs());
    let report = orders.report();
    if has("--json") {
        let mut json = serde_json::json!(report);
        if let Some(pairs) = pairs {
            json["pairs"] = serde_json::json!(pairs);
        }
        println!(
            "{}",
            serde_json::to_string_pretty(&json).expect("it serializes")
        );
        return ExitCode::SUCCESS;
    }
    let asked = method.map(|name| orders.named(&report, name));
    if let (Some(name), Some([])) = (method, asked.as_deref()) {
        let all = report.methods.iter().map(|m| &m.method);
        let all: Vec<&str> = all.chain(&report.quiet).map(String::as_str).collect();
        eprintln!("no method that writes has the name {name}. Those that write:");
        for m in all {
            eprintln!("  {m}");
        }
        return ExitCode::from(1);
    }
    print!("{}", render(&report, asked.as_deref(), has("--all")));
    for p in pairs.into_iter().flatten() {
        let order = match &p.order {
            Before::Always => "always before".to_string(),
            Before::Maybe => "maybe before".to_string(),
            Before::Unknown(why) => format!("order unknown ({why}) with"),
        };
        println!("\n{}\n  {order}\n{}", p.first, p.then);
    }
    ExitCode::SUCCESS
}

/// `keel sketch effects <sketch> <links> <effects> [<repository>]`: ties the effects of a
/// code base to the steps of a sketch. Exit code 0 when every one is decided, 2 otherwise,
/// 1 on an input error.
fn sketch_effects(args: &[String]) -> ExitCode {
    use keel::effects::{Inventory, Links, render, report};
    let fail = |msg: &str| {
        eprintln!("{msg}\n\n{USAGE}");
        ExitCode::from(1)
    };
    let mut files = Vec::new();
    let mut map = None;
    let mut as_json = false;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--json" => as_json = true,
            "--map" => match it.next() {
                Some(m) => map = Some(m),
                None => return fail("--map takes a file"),
            },
            _ if a.starts_with("--") => return fail(&format!("unknown option {a}")),
            _ => files.push(a),
        }
    }
    let (sketch, links, effects, repository) = match files[..] {
        [s, l, e] => (s, l, e, None),
        [s, l, e, r] => (s, l, e, Some(r)),
        _ => {
            return fail(
                "keel sketch effects takes a sketch, a links file, an inventory and, to read the quotes again, a repository",
            );
        }
    };
    let input_error = |file: &str, e: &dyn std::fmt::Display| {
        eprintln!("{file}: {e}");
        ExitCode::from(1)
    };
    let read = |file: &String| {
        std::fs::read_to_string(file).map_err(|e| eprintln!("cannot read {file}: {e}"))
    };
    let (Ok(sketch_text), Ok(links_text), Ok(effects_text)) =
        (read(sketch), read(links), read(effects))
    else {
        return ExitCode::from(1);
    };
    let compiled = match keel::sketch_file::compile(&sketch_text) {
        Ok(s) => s,
        Err(errs) => {
            errs.iter().for_each(|e| eprintln!("{sketch}: {e}"));
            return ExitCode::from(1);
        }
    };
    let inventory = match Inventory::parse(&effects_text) {
        Ok(i) => i,
        Err(e) => return input_error(effects, &e),
    };
    let links = match Links::parse(&links_text, &compiled) {
        Ok(l) => l,
        Err(errs) => {
            errs.iter().for_each(|e| eprintln!("{links}: {e}"));
            return ExitCode::from(1);
        }
    };
    let model = match map {
        None => None,
        Some(file) => {
            let Ok(text) = read(file) else {
                return ExitCode::from(1);
            };
            match keel::sketch_replay::model(&sketch_text, &text) {
                Ok(m) => Some(m),
                Err(errs) => {
                    errs.iter().for_each(|e| eprintln!("{file}: {e}"));
                    return ExitCode::from(1);
                }
            }
        }
    };
    let mut at = repository.map(|dir| {
        move |rev: &str, path: &str| keel::sourcing::git_show(std::path::Path::new(dir), rev, path)
    });
    let r = report(
        &sketch_text,
        &compiled,
        &links,
        &inventory,
        model.as_ref(),
        at.as_mut().map(|f| f as keel::effects::Read),
    );
    if as_json {
        println!("{}", serde_json::to_string_pretty(&r).unwrap());
    } else {
        print!("{}", render(&r));
    }
    if r.settled() {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(2)
    }
}

/// `keel sketch <file> ...`: checks a sketch file, one design or all of them. A hypothesis no
/// source settles, and that the command line does not choose, is explored both ways.
fn sketch_file_run(args: &[String]) -> ExitCode {
    use keel::sketch_interp::{
        RunConfig, check, matrix, properties_for, render_check, render_matrix, wrong_ends,
    };
    use keel::sketch_ways::{
        cite, export, hypotheses, overall_checks, render_basis, render_dependence,
        render_overall_line, render_overall_matrix, steps, ways,
    };
    use keel::sourcing::{Sources, resolve};
    let fail = |msg: String| {
        eprintln!("{msg}\n\n{USAGE}");
        ExitCode::from(1)
    };
    let stop = |msg: String| {
        eprintln!("{msg}");
        ExitCode::from(1)
    };
    let file = &args[0];
    let (sk, sketch_sha256) = match read_sketch(file) {
        Ok(x) => x,
        Err(e) => return stop(e),
    };
    let o = match sketch_options(&sk, &args[1..], &format!("keel sketch {file}"), true) {
        Ok(o) => o,
        Err(e) => return fail(e),
    };
    for (on, option) in [(o.export, "--export"), (o.every_end, "--every-end")] {
        if on && o.design.is_none() {
            return fail(format!("{option} needs --design"));
        }
    }
    let flag = o.flags.first().map(|f| format!("--{f}"));
    if o.predictions.is_some() {
        for (on, option) in [
            (o.design.is_some(), "--design"),
            (!o.faults.is_empty(), "--faults"),
            (flag.is_some(), flag.as_deref().unwrap_or("")),
            (o.json, "--json"),
        ] {
            if on {
                return fail(format!(
                    "--predictions does not take {option}: the file says what to compare"
                ));
            }
        }
    } else if o.design.is_none() {
        for (on, option, what) in [
            (!o.faults.is_empty(), "--faults", "faults"),
            (flag.is_some(), flag.as_deref().unwrap_or(""), "actors"),
        ] {
            if on {
                return fail(format!(
                    "{option} runs one design: the matrix takes its {what} from the file's scenarios"
                ));
            }
        }
    }
    // Checks the names, the sizes and the choices of hypotheses.
    let cfg = match o.config(&sk) {
        Ok(c) => c,
        Err(e) => return fail(e),
    };
    let sources = match o.sources.as_deref().map(Sources::read).transpose() {
        Ok(s) => s,
        Err(e) => return stop(e),
    };
    if let (Some(path), Some(s)) = (&o.sources, &sources) {
        let errors = s.validate(&steps(&sk), &hypotheses(&sk));
        if !errors.is_empty() {
            return stop(format!("{path}:\n  {}", errors.join("\n  ")));
        }
    }
    let chosen: std::collections::BTreeMap<String, bool> = o
        .assume
        .iter()
        .map(|k| (k.clone(), true))
        .chain(o.withdraw.iter().map(|k| (k.clone(), false)))
        .collect();
    if let Some(path) = &o.predictions {
        let given = keel::sketch_predictions::Given {
            params: o.params,
            chosen,
            sources: sources.unwrap_or_default(),
            max_states: o.max_states,
        };
        return match file_predictions(&sk, (file, &sketch_sha256), path, &given) {
            Ok(text) => {
                print!("{text}");
                ExitCode::SUCCESS
            }
            Err(e) => stop(e),
        };
    }
    let uses = match &sources {
        Some(s) => resolve(&hypotheses(&sk), s, &chosen),
        None => resolve(&hypotheses(&sk), &Sources::default(), &chosen),
    };
    let ways = match ways(&sk, &uses) {
        Ok(w) => w,
        Err(e) => return fail(e),
    };
    let several = ways.each.len() > 1;
    if o.every_end && several {
        return fail(format!(
            "--every-end needs {} settled: a source, --assume or --withdraw",
            ways.keys(&sk).join(" and ")
        ));
    }
    let basis = render_basis(&sk, &uses, sources.as_ref());
    let cfgs = ways.each.iter().map(|on| RunConfig {
        hypotheses: on.clone(),
        ..cfg.clone()
    });
    let Some(code) = &o.design else {
        // One way at a time: each check releases its graph before the next.
        let mut ms = Vec::new();
        for cfg in cfgs {
            match matrix(&sk, &cfg) {
                Ok(m) => ms.push(m),
                Err(e) => return stop(format!("{file}: {e}")),
            }
        }
        if let Some(s) = &sources {
            for c in ms.iter_mut().flat_map(|m| &mut m.checks) {
                cite(c, s);
            }
        }
        if o.json && several {
            let runs: Vec<_> = ms.iter().map(|m| m.checks.as_slice()).collect();
            print_json(&serde_json::json!({
                "unsettled": ways.keys(&sk),
                "verdicts": overall_checks(&sk, &ways, &runs),
                "runs": ms,
            }));
        } else if o.json {
            print_json(&ms);
        } else {
            print!("{basis}");
            if several {
                println!("{}", render_overall_matrix(&sk, &ways, &ms));
            }
            let each: Vec<String> = ms.iter().map(|m| render_matrix(&sk, m)).collect();
            print!("{}", each.join("\n"));
            if several {
                print!("\n{}", render_dependence(&sk, &ways, &ms));
            }
        }
        return ExitCode::SUCCESS;
    };
    let d = match design_of(&sk, code) {
        Ok(d) => d,
        Err(e) => return fail(e),
    };
    // Way by way, its checks and, with --every-end, the kind of wrong end each one shows.
    let mut per_way: Vec<Vec<keel::sketch_interp::FileCheck>> = Vec::new();
    let mut kinds: Vec<Option<String>> = Vec::new();
    for cfg in cfgs {
        let mut checks = Vec::new();
        for prop in properties_for(&sk, &cfg) {
            let ends = if o.every_end {
                wrong_ends(&sk, &d, &cfg, &prop)
            } else {
                Ok(Vec::new())
            };
            let ends = match ends {
                Ok(e) => e,
                Err(e) => return stop(format!("{file}: {e}")),
            };
            if ends.is_empty() {
                match check(&sk, &d, &cfg, &prop) {
                    Ok(c) => checks.push(c),
                    Err(e) => return stop(format!("{file}: {e}")),
                }
                kinds.push(None);
            }
            for e in ends {
                kinds.push(Some(e.line()));
                checks.push(e.check);
            }
        }
        if let Some(s) = &sources {
            for c in &mut checks {
                cite(c, s);
            }
        }
        per_way.push(checks);
    }
    let runs: Vec<_> = per_way.iter().map(Vec::as_slice).collect();
    let overall = if several {
        overall_checks(&sk, &ways, &runs)
    } else {
        Vec::new()
    };
    let checks: Vec<_> = per_way.iter().flatten().collect();
    if o.export {
        let all: Vec<_> = checks
            .iter()
            .filter_map(|c| export(&sk, c, sources.as_ref()))
            .collect();
        print_json(&all);
    } else if o.json && several {
        print_json(&serde_json::json!({
            "unsettled": ways.keys(&sk),
            "verdicts": overall,
            "checks": checks,
        }));
    } else if o.json {
        print_json(&checks);
    } else {
        print!("{basis}");
        for (c, kind) in checks.iter().zip(&kinds) {
            if let Some(k) = kind {
                println!("{k}");
            }
            println!("{}", render_check(&sk, c));
        }
        for c in &overall {
            println!("{}", render_overall_line(&sk, &ways, c));
        }
    }
    ExitCode::SUCCESS
}

fn print_json(v: &impl serde::Serialize) {
    println!("{}", serde_json::to_string_pretty(v).unwrap());
}

/// A sketch file and its SHA-256, from one reading.
fn read_sketch(file: &str) -> Result<(keel::sketch_file::Sketch, String), String> {
    let bytes = std::fs::read(file).map_err(|e| format!("{file}: cannot read it: {e}"))?;
    let sha256 = keel::predictions::hex(&keel::predictions::sha256(&bytes));
    let text = String::from_utf8(bytes).map_err(|_| format!("{file}: not UTF-8"))?;
    let sk = keel::sketch_file::compile(&text).map_err(|errs| {
        let all: Vec<String> = errs.iter().map(|e| format!("{file}: {e}")).collect();
        all.join("\n")
    })?;
    Ok((sk, sha256))
}

/// Compares frozen predictions with the verdicts of a sketch file, unless that file changed
/// since they were frozen.
fn file_predictions(
    sk: &keel::sketch_file::Sketch,
    (file, sha256): (&str, &str),
    path: &str,
    given: &keel::sketch_predictions::Given,
) -> Result<String, String> {
    use keel::predictions::{Comparison, SketchFile, keel_version, read_frozen, render};
    let f = read_frozen(path)?;
    if let Some(then) = f.sketch.as_deref().filter(|h| *h != sha256) {
        return Err(format!(
            "{file}: changed after the predictions were frozen at {}\n  frozen with SHA-256 {then}\n  now SHA-256         {sha256}",
            f.at
        ));
    }
    let c = keel::sketch_predictions::compare(sk, &f.predictions, given)
        .map_err(|e| format!("{path}: {e}"))?;
    let cmp = Comparison {
        file: path.to_string(),
        sha256: f.sha256,
        frozen_at: f.at,
        keel: keel_version(),
        sketch: Some(SketchFile {
            file: file.to_string(),
            sha256: sha256.to_string(),
            frozen: f.sketch.is_some(),
            sizes: c.sizes,
        }),
        rows: c.rows,
    };
    let lines = c.hypotheses.iter().map(|l| format!("{l}\n"));
    Ok(lines.collect::<String>() + &render(&cmp))
}

fn sketch(args: &[String]) -> ExitCode {
    use keel::sketch::{
        Config, Prop, Requeue, SPECIFIED, STRICT, compare_with, render_mermaid, render_text, search,
    };
    let mut cfg = Config {
        props: SPECIFIED.to_vec(),
        ..Config::default()
    };
    let mut json = false;
    let mut compare = true;
    let mut mermaid = false;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--json" => json = true,
            "--strict" => cfg.props = STRICT.to_vec(),
            "--rows-settle" => {
                cfg.props = STRICT.to_vec();
                cfg.props.push(Prop::RowsSettle);
            }
            "--business-row" => cfg.business_row = true,
            "--exhaustive" => cfg.guided = false,
            "--updates" => cfg.updates = true,
            "--deletes" => {
                cfg.updates = true;
                cfg.deletes = true;
            }
            "--keyed-effect" => cfg.keyed_effect = true,
            "--db-errors" => cfg.db_errors = true,
            "--state-effect" => {
                cfg.updates = true;
                cfg.state_effect = true;
            }
            "--versioned-write" => cfg.versioned = true,
            "--no-compare" => compare = false,
            "--fix-producer" => cfg.fix_producer = true,
            "--mermaid" => mermaid = true,
            "--requeue" => match it.next().map(String::as_str) {
                Some("any") => cfg.requeue = Requeue::Any,
                Some("head") => cfg.requeue = Requeue::Head,
                Some("tail") => cfg.requeue = Requeue::Tail,
                _ => {
                    eprintln!("--requeue expects any, head or tail\n\n{USAGE}");
                    return ExitCode::from(1);
                }
            },
            "--consumers" => match it.next().map(String::as_str) {
                Some("1") => cfg.consumers = 1,
                Some("2") => cfg.consumers = 2,
                _ => {
                    eprintln!("--consumers expects 1 or 2\n\n{USAGE}");
                    return ExitCode::from(1);
                }
            },
            "--messages" => match it.next().map(String::as_str) {
                Some("1") => cfg.messages = 1,
                Some("2") => cfg.messages = 2,
                _ => {
                    eprintln!("--messages expects 1 or 2\n\n{USAGE}");
                    return ExitCode::from(1);
                }
            },
            other => {
                eprintln!("unknown option '{other}'\n\n{USAGE}");
                return ExitCode::from(1);
            }
        }
    }
    if cfg.updates {
        // Two changes to one scannable business row; every-change in place of no-loss.
        cfg.messages = 2;
        cfg.business_row = true;
        cfg.props = vec![
            Prop::EveryChange,
            Prop::AtMostOnce,
            Prop::AckAfterPersist,
            Prop::NoGhost,
            Prop::Quiescence,
            Prop::RowsSettle,
        ];
        if cfg.state_effect {
            // Setting a value twice is setting it once: at-most-once gives way to
            // converges, which catches an older value written last.
            cfg.deletes = false;
            cfg.props.retain(|&p| p != Prop::AtMostOnce);
            cfg.props.push(Prop::Converges);
        }
    }
    let mut r = search(&cfg);
    let (baseline, what) = if cfg.state_effect && cfg.versioned {
        let b = Config {
            versioned: false,
            ..cfg.clone()
        };
        (b, "without the versioned write")
    } else if cfg.db_errors {
        let b = Config {
            db_errors: false,
            ..cfg.clone()
        };
        (b, "without database errors")
    } else if cfg.state_effect {
        // An effect that counts has no value to converge: nothing to compare with.
        compare = false;
        (cfg.clone(), "")
    } else if cfg.updates {
        let b = Config {
            updates: false,
            deletes: false,
            ..cfg.clone()
        };
        (b, "with one change per business row")
    } else if cfg.consumers > 1 {
        let b = Config {
            consumers: 1,
            ..cfg.clone()
        };
        (b, "with one consumer")
    } else if cfg.keyed_effect {
        let b = Config {
            keyed_effect: false,
            ..cfg.clone()
        };
        (b, "with an effect that is not keyed")
    } else if cfg.props.contains(&Prop::RowsSettle) {
        let b = Config {
            props: STRICT.to_vec(),
            ..cfg.clone()
        };
        (b, "under the five properties of --strict")
    } else {
        let b = Config {
            props: SPECIFIED.to_vec(),
            ..cfg.clone()
        };
        (b, "under no-loss, at-most-once and ack-after-persist alone")
    };
    if compare
        && (cfg.updates
            || cfg.consumers > 1
            || cfg.keyed_effect
            || cfg.db_errors
            || cfg.props.len() > SPECIFIED.len())
    {
        compare_with(&mut r, &cfg, &baseline, what);
    }
    if json {
        println!("{}", serde_json::to_string_pretty(&r).unwrap());
    } else if mermaid {
        print!("{}", render_mermaid(&r));
    } else {
        print!("{}", render_text(&r));
    }
    ExitCode::SUCCESS
}

fn unknowns(args: &[String]) -> ExitCode {
    use keel::unknowns::{Fact, UnknownsOutcome};
    let mut problem: Option<Problem> = None;
    let mut design: Option<keel::protocol::Protocol> = None;
    let mut facts: Vec<Fact> = Vec::new();
    let mut json = false;
    let fail = |msg: String| {
        eprintln!("{msg}");
        ExitCode::from(1)
    };
    let mut it = args.iter();
    while let Some(a) = it.next() {
        if a == "--json" {
            json = true;
            continue;
        }
        let Some(value) = it.next() else {
            return fail(format!("{a} expects a value\n\n{USAGE}"));
        };
        match a.as_str() {
            "--scenario" => match catalog::scenario(value) {
                Some(p) => problem = Some(p),
                None => {
                    return fail(format!(
                        "unknown scenario '{value}'; available: {}",
                        catalog::SCENARIOS.join(", ")
                    ));
                }
            },
            "--problem" => match read_json::<Problem>(value, "problem") {
                Ok(p) => problem = Some(p),
                Err(e) => return fail(e),
            },
            "--protocol" | "--protocol-file" => match load_design(a, value) {
                Ok(p) => design = Some(p),
                Err(e) => return fail(e),
            },
            "--unknown" => match Fact::parse(value) {
                Ok(f) => facts.push(f),
                Err(e) => return fail(e),
            },
            other => return fail(format!("unknown option '{other}'\n\n{USAGE}")),
        }
    }
    let Some(design) = design else {
        return fail(format!(
            "unknowns needs the design: --protocol <id> or --protocol-file <file.json>\n\n{USAGE}"
        ));
    };
    let problem = problem.unwrap_or_else(catalog::db_first_problem);
    if let Err(errors) = problem.validate() {
        return fail(format!("invalid problem:\n  - {}", errors.join("\n  - ")));
    }
    let report = match keel::unknowns::unknowns(&problem, &design, &facts) {
        Ok(r) => r,
        Err(e) => return fail(e),
    };
    if json {
        println!("{}", serde_json::to_string_pretty(&report).unwrap());
    } else {
        print!("{}", keel::unknowns::render_text(&report));
    }
    if report.outcome == UnknownsOutcome::AlwaysVerified {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(2)
    }
}

fn sketch_presence(args: &[String]) -> ExitCode {
    use keel::sketch_presence::{
        Check, Config, Design, Fault, HYPOTHESES, MAX_CONN, Prop, STEPS, check, cite, export,
        matrix, overall_checks, render_basis, render_check, render_dependence, render_matrix,
        render_overall_line, render_overall_matrix, runs as hypothesis_runs, wrong_ends,
    };
    use keel::sourcing::{Sources, Use, resolve};
    use std::collections::BTreeMap;
    let mut cfg = Config::default();
    let (mut json, mut exported, mut every_end, mut design) = (false, false, false, None);
    let mut sources: Option<Sources> = None;
    let mut sources_bytes: Vec<u8> = Vec::new();
    let mut predictions: Option<String> = None;
    let (mut report_file, mut every_value): (Option<String>, bool) = (None, false);
    let mut chosen: BTreeMap<String, bool> = BTreeMap::new();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--presence" => {}
            "--json" => json = true,
            "--export" => exported = true,
            "--every-end" => every_end = true,
            "--every-value" => every_value = true,
            "--report" => match it.next() {
                Some(path) => report_file = Some(path.clone()),
                None => {
                    eprintln!("--report expects a file\n\n{USAGE}");
                    return ExitCode::from(1);
                }
            },
            "--manual" => cfg.manual = true,
            "--heartbeat-before-close" => {
                chosen.insert("heartbeat_before_close".to_string(), true);
            }
            "--assume" | "--withdraw" => {
                let key = it.next().map(String::as_str).unwrap_or("");
                if !HYPOTHESES.iter().any(|h| h.key == key) {
                    let known: Vec<&str> = HYPOTHESES.iter().map(|h| h.key).collect();
                    eprintln!("{a} expects a hypothesis: {}\n\n{USAGE}", known.join(", "));
                    return ExitCode::from(1);
                }
                chosen.insert(key.to_string(), a == "--assume");
            }
            "--sources" => {
                let Some(path) = it.next() else {
                    eprintln!("--sources expects a file\n\n{USAGE}");
                    return ExitCode::from(1);
                };
                match Sources::read(path) {
                    Ok(s) => {
                        let errors = s.validate(&STEPS, &HYPOTHESES);
                        if !errors.is_empty() {
                            eprintln!("{path}:\n  {}", errors.join("\n  "));
                            return ExitCode::from(1);
                        }
                        sources = Some(s);
                        sources_bytes = std::fs::read(path).unwrap_or_default();
                    }
                    Err(e) => {
                        eprintln!("{e}");
                        return ExitCode::from(1);
                    }
                }
            }
            "--predictions" => match it.next() {
                Some(path) => predictions = Some(path.clone()),
                None => {
                    eprintln!("--predictions expects a file\n\n{USAGE}");
                    return ExitCode::from(1);
                }
            },
            "--connections" => match it.next().and_then(|v| v.parse::<usize>().ok()) {
                Some(n @ 1..=MAX_CONN) => cfg.connections = n,
                _ => {
                    eprintln!("--connections expects 1, 2 or 3\n\n{USAGE}");
                    return ExitCode::from(1);
                }
            },
            "--max-states" => match it.next().and_then(|v| v.parse::<usize>().ok()) {
                Some(n) if n > 0 => cfg.max_states = n,
                _ => {
                    eprintln!("--max-states expects a positive number\n\n{USAGE}");
                    return ExitCode::from(1);
                }
            },
            "--design" => match it.next().and_then(|v| Design::parse(v)) {
                Some(d) => design = Some(d),
                None => {
                    eprintln!(
                        "--design expects separate|atomic + loaded|guarded|versioned [+hb] [+rec] [+tomb] [+excl] (versioned needs atomic)\n\n{USAGE}"
                    );
                    return ExitCode::from(1);
                }
            },
            "--faults" => {
                let Some(list) = it.next() else {
                    eprintln!("--faults expects a list: lapse, crash\n\n{USAGE}");
                    return ExitCode::from(1);
                };
                cfg.faults.clear();
                for name in list.split(',').filter(|x| !x.is_empty()) {
                    match Fault::parse(name) {
                        Some(f) if !cfg.faults.contains(&f) => cfg.faults.push(f),
                        Some(_) => {}
                        None => {
                            eprintln!("unknown fault '{name}': lapse, crash\n\n{USAGE}");
                            return ExitCode::from(1);
                        }
                    }
                }
            }
            other => {
                eprintln!("unknown option '{other}' for keel sketch --presence\n\n{USAGE}");
                return ExitCode::from(1);
            }
        }
    }
    if exported && design.is_none() {
        eprintln!("--export needs --design\n\n{USAGE}");
        return ExitCode::from(1);
    }
    if every_end && design.is_none() {
        eprintln!("--every-end needs --design\n\n{USAGE}");
        return ExitCode::from(1);
    }
    for (on, flag) in [
        (report_file.is_some(), "--report"),
        (every_value, "--every-value"),
    ] {
        if on && (design.is_some() || predictions.is_some()) {
            eprintln!(
                "{flag} runs the matrix: it takes neither --design nor --predictions\n\n{USAGE}"
            );
            return ExitCode::from(1);
        }
        if on && (cfg.manual || !cfg.faults.is_empty()) {
            eprintln!(
                "{flag} runs every scenario: it takes neither --faults nor --manual\n\n{USAGE}"
            );
            return ExitCode::from(1);
        }
    }
    if every_value && json {
        eprintln!("--every-value prints text: it does not take --json\n\n{USAGE}");
        return ExitCode::from(1);
    }
    let empty = Sources::default();
    let src = sources.as_ref().unwrap_or(&empty);
    if let Some(path) = predictions {
        return presence_predictions(&path, &cfg, src, &chosen);
    }
    let uses = resolve(&HYPOTHESES, src, &chosen);
    let runs = match hypothesis_runs(&uses) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("{e}\n\n{USAGE}");
            return ExitCode::from(1);
        }
    };
    let unsettled: Vec<&str> = uses
        .iter()
        .filter(|u| u.how == Use::BothWays)
        .map(|u| u.key)
        .collect();
    if every_end && runs.len() > 1 {
        eprintln!(
            "--every-end needs {} settled: a source, --assume or --withdraw\n\n{USAGE}",
            unsettled.join(" and ")
        );
        return ExitCode::from(1);
    }
    let basis = render_basis(&uses, sources.as_ref());
    match design {
        Some(d) => {
            // Per run (one per value of the hypotheses), its checks and, with --every-end,
            // the kind of wrong end each converge check shows.
            let mut per_run: Vec<(keel::sketch_presence::Values, Vec<Check>)> = Vec::new();
            let mut kinds: Vec<Option<String>> = Vec::new();
            for &v in &runs {
                let cfg = cfg.with_values(v);
                let mut checks = Vec::new();
                let ends = if every_end {
                    wrong_ends(&d, &cfg)
                } else {
                    Vec::new()
                };
                if ends.is_empty() {
                    checks.push(check(&d, &cfg, Prop::Converge));
                    kinds.push(None);
                }
                for e in ends {
                    kinds.push(Some(format!(
                        "wrong end: row {}, expected {}",
                        e.row, e.expected
                    )));
                    checks.push(e.check);
                }
                if cfg.manual {
                    checks.push(check(&d, &cfg, Prop::Manual));
                    kinds.push(None);
                }
                if let Some(s) = &sources {
                    for c in &mut checks {
                        cite(c, s);
                    }
                }
                per_run.push((v, checks));
            }
            let every: Vec<(keel::sketch_presence::Values, &[Check])> =
                per_run.iter().map(|(v, c)| (*v, c.as_slice())).collect();
            let overall = if runs.len() > 1 {
                overall_checks(&every)
            } else {
                Vec::new()
            };
            let checks: Vec<&Check> = per_run.iter().flat_map(|(_, c)| c).collect();
            if exported {
                let ex: Vec<_> = checks
                    .iter()
                    .filter_map(|c| export(c, sources.as_ref()))
                    .collect();
                println!("{}", serde_json::to_string_pretty(&ex).unwrap());
            } else if json && runs.len() > 1 {
                let out = serde_json::json!({
                    "unsettled": unsettled,
                    "verdicts": overall,
                    "checks": checks,
                });
                println!("{}", serde_json::to_string_pretty(&out).unwrap());
            } else if json {
                println!("{}", serde_json::to_string_pretty(&checks).unwrap());
            } else {
                print!("{basis}");
                for (c, kind) in checks.iter().zip(&kinds) {
                    if let Some(k) = kind {
                        println!("{k}");
                    }
                    println!("{}", render_check(c));
                }
                for o in &overall {
                    println!("{}", render_overall_line(o, &unsettled));
                }
            }
        }
        None => {
            let sets = match keel::sketch_report::presence::sets_to_run(&uses, every_value) {
                Ok(s) => s,
                Err(e) => {
                    eprintln!("{e}\n\n{USAGE}");
                    return ExitCode::from(1);
                }
            };
            // One set of values at a time: each check releases its graph before the next.
            let mut ms: Vec<_> = runs
                .iter()
                .map(|&v| matrix(cfg.connections, v, cfg.max_states))
                .collect();
            let mut compared: Vec<_> = sets
                .iter()
                .filter(|(v, _)| !runs.contains(v))
                .map(|&(v, _)| matrix(cfg.connections, v, cfg.max_states))
                .collect();
            if let Some(s) = &sources {
                for m in ms.iter_mut().chain(compared.iter_mut()) {
                    for c in &mut m.checks {
                        cite(c, s);
                    }
                }
            }
            if json && ms.len() > 1 {
                let every: Vec<(keel::sketch_presence::Values, &[Check])> = ms
                    .iter()
                    .map(|m| (m_values(m), m.checks.as_slice()))
                    .collect();
                let out = serde_json::json!({
                    "unsettled": unsettled,
                    "verdicts": overall_checks(&every),
                    "runs": ms,
                });
                println!("{}", serde_json::to_string_pretty(&out).unwrap());
            } else if json {
                println!("{}", serde_json::to_string_pretty(&ms).unwrap());
            } else {
                print!("{basis}");
                if ms.len() > 1 {
                    print!("{}", render_overall_matrix(&ms, &unsettled));
                    println!();
                }
                for (i, m) in ms.iter().enumerate() {
                    if i > 0 {
                        println!();
                    }
                    print!("{}", render_matrix(m));
                }
                if ms.len() > 1 {
                    println!();
                    print!("{}", render_dependence(&ms, &unsettled));
                }
                if !compared.is_empty() {
                    println!(
                        "\nFor comparison (--every-value), values of the hypotheses the sources or the command line rule out:"
                    );
                    for m in &compared {
                        println!();
                        print!("{}", render_matrix(m));
                    }
                }
            }
            if let Some(path) = report_file {
                let role = |m: &keel::sketch_presence::Matrix| {
                    sets.iter()
                        .find(|(v, _)| v.effective() == m_values(m).effective())
                        .map_or(keel::sketch_report::Role::InPlay, |(_, r)| *r)
                };
                let mut all: Vec<_> = ms.iter().chain(&compared).map(|m| (m, role(m))).collect();
                all.sort_by_key(|(m, _)| {
                    let v = m_values(m).effective();
                    u8::from(v.heartbeat_write_before_close) + u8::from(v.heartbeat_before_close)
                });
                let run = keel::sketch_report::presence::Run {
                    connections: cfg.connections,
                    max_states: cfg.max_states,
                    uses: &uses,
                    sources: sources.as_ref().map(|s| (s, sources_bytes.as_slice())),
                    command: std::env::args().skip(1).collect(),
                };
                let report = keel::sketch_report::presence::build(&run, &all);
                let text = serde_json::to_string(&report).unwrap() + "\n";
                if let Err(e) = std::fs::write(&path, text) {
                    eprintln!("{path}: {e}");
                    return ExitCode::from(1);
                }
            }
        }
    }
    ExitCode::SUCCESS
}

/// The values of the hypotheses a matrix ran with.
fn m_values(m: &keel::sketch_presence::Matrix) -> keel::sketch_presence::Values {
    keel::sketch_presence::Values {
        heartbeat_write_before_close: m.heartbeat_write_before_close,
        heartbeat_before_close: m.heartbeat_before_close,
    }
}

fn sources(args: &[String]) -> ExitCode {
    use keel::sourcing::{CitationState, ReadFailure, Sources, check_citations, git_show};
    use std::path::Path;
    let usage = || {
        eprintln!(
            "usage: keel sources check <sources.json> <repository> [--repo <name>=<path>]... [--json]\n\n{USAGE}"
        );
        ExitCode::from(1)
    };
    let (Some("check"), Some(file), Some(repo)) =
        (args.first().map(String::as_str), args.get(1), args.get(2))
    else {
        return usage();
    };
    let mut named: Vec<(String, String)> = Vec::new();
    let mut as_json = false;
    let mut it = args[3..].iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--json" => as_json = true,
            "--repo" => match it.next().and_then(|v| v.split_once('=')) {
                Some((name, path)) => named.push((name.to_string(), path.to_string())),
                None => return usage(),
            },
            _ => return usage(),
        }
    }
    let s = match Sources::read(file) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::from(1);
        }
    };
    let mut read = |name: Option<&str>, rev: &str, path: &str| -> Result<String, ReadFailure> {
        let dir = match name {
            None => repo.as_str(),
            Some(n) => named
                .iter()
                .find(|(k, _)| k == n)
                .map(|(_, p)| p.as_str())
                .ok_or(ReadFailure::NoClone)?,
        };
        git_show(Path::new(dir), rev, path)
    };
    let rows = check_citations(&s, &mut read);
    let count = |state: CitationState| rows.iter().filter(|r| r.state == state).count();
    let found = count(CitationState::Found);
    if as_json {
        #[derive(serde::Serialize)]
        struct Checked<'a> {
            checks: &'a [keel::sourcing::CitationCheck],
        }
        let out = Checked { checks: &rows };
        println!("{}", serde_json::to_string_pretty(&out).unwrap());
    } else {
        for r in &rows {
            if r.ok() {
                println!("ok    {}  {}", r.fact, r.citation);
            } else {
                println!("FAIL  {}  {}\n      {}", r.fact, r.citation, r.detail);
            }
        }
        println!(
            "\n{} citation(s): {found} found in their lines, {} elsewhere in their file, {} missing, {} not checked.",
            rows.len(),
            count(CitationState::Elsewhere),
            count(CitationState::Missing),
            count(CitationState::Unreadable),
        );
    }
    if found == rows.len() {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(1)
    }
}

/// `keel predictions freeze <file> [--sketch <sketch file>]`.
fn predictions(args: &[String]) -> ExitCode {
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let (file, sketch) = match args[..] {
        ["freeze", file] => (file, None),
        ["freeze", file, "--sketch", sketch] | ["freeze", "--sketch", sketch, file] => {
            (file, Some(sketch))
        }
        _ => {
            eprintln!("usage: keel predictions freeze <file> [--sketch <sketch file>]\n\n{USAGE}");
            return ExitCode::from(1);
        }
    };
    match freeze_predictions(file, sketch) {
        Ok(record) => {
            println!("{record}");
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("{e}");
            ExitCode::from(1)
        }
    }
}

/// With the sketch file, the names of the predictions are checked first: once frozen, they
/// cannot be corrected.
fn freeze_predictions(file: &str, sketch: Option<&str>) -> Result<String, String> {
    use keel::predictions::{Predictions, freeze};
    let text = std::fs::read_to_string(file).map_err(|e| format!("{file}: {e}"))?;
    let p = Predictions::parse(&text).map_err(|e| format!("{file}: {e}"))?;
    let Some(path) = sketch else {
        // Presence is also a native sketch, whose predictions have no file.
        if p.sketch != "presence" {
            return Err(format!(
                "{file}: predictions for the {} sketch need --sketch <its file>: once frozen without it, nothing would show whether that file changed",
                p.sketch
            ));
        }
        return freeze(file, None);
    };
    let (sk, sha256) = read_sketch(path)?;
    keel::sketch_predictions::validate(&sk, &p).map_err(|e| format!("{file}: {e}"))?;
    freeze(file, Some((&sha256, path)))
}

/// Compares frozen predictions with the presence sketch's verdicts.
fn presence_predictions(
    path: &str,
    cfg: &keel::sketch_presence::Config,
    sources: &keel::sourcing::Sources,
    chosen: &std::collections::BTreeMap<String, bool>,
) -> ExitCode {
    use keel::predictions::{Comparison, Computed, Expected, Row, outcome, read_frozen, render};
    use keel::sketch_presence::{
        Config, Design, Fault, HYPOTHESES, Overall, Prop, check, overall, runs as hypothesis_runs,
    };
    use keel::sourcing::resolve;
    let frozen = match read_frozen(path) {
        Ok(x) => x,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::from(1);
        }
    };
    let p = frozen.predictions;
    if p.sketch != "presence" {
        eprintln!(
            "{path}: predictions for the {} sketch, not presence",
            p.sketch
        );
        return ExitCode::from(1);
    }
    if frozen.sketch.is_some() || !p.params.is_empty() {
        let why = if frozen.sketch.is_some() {
            "were frozen for a sketch file"
        } else {
            "give the sizes of a sketch file (params)"
        };
        eprintln!(
            "{path}: these predictions {why}: compare them with keel sketch <file> --predictions"
        );
        return ExitCode::from(1);
    }
    for k in p.hypotheses.keys() {
        if !HYPOTHESES.iter().any(|h| h.key == k) {
            eprintln!("{path}: unknown hypothesis '{k}'");
            return ExitCode::from(1);
        }
    }
    // The predictions say under which hypotheses they are made; the command line may not
    // say otherwise.
    for (k, v) in &p.hypotheses {
        if chosen.get(k).is_some_and(|c| c != v) {
            eprintln!(
                "{path}: the predictions are made with {k} {}, the command line says otherwise",
                if *v { "assumed" } else { "withdrawn" }
            );
            return ExitCode::from(1);
        }
    }
    let mut choice = chosen.clone();
    choice.extend(p.hypotheses.clone());
    let uses = resolve(&HYPOTHESES, sources, &choice);
    // Settled, each hypothesis takes one value and there is one run; with one explored
    // every way, each verdict is the same every way or CONDITIONAL.
    let runs = match hypothesis_runs(&uses) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("{path}: {e}");
            return ExitCode::from(1);
        }
    };
    if runs.len() == 1
        && let Some(x) = p
            .predictions
            .iter()
            .find(|x| x.verdict == Expected::Conditional)
    {
        eprintln!(
            "{path}: {} {} expects conditional, but the hypotheses are settled ({}): conditional needs one explored every way",
            x.design,
            x.property,
            uses.iter().map(|u| u.line()).collect::<Vec<_>>().join("; ")
        );
        return ExitCode::from(1);
    }
    let connections = p.connections.unwrap_or(cfg.connections);
    // The same range as --connections: the model holds at most MAX_CONN connections.
    if !(1..=keel::sketch_presence::MAX_CONN).contains(&connections) {
        eprintln!("{path}: connections must be 1, 2 or 3, the predictions say {connections}");
        return ExitCode::from(1);
    }
    let mut rows = Vec::new();
    for x in &p.predictions {
        let Some(d) = Design::parse(&x.design) else {
            eprintln!("{path}: unknown design '{}'", x.design);
            return ExitCode::from(1);
        };
        let mut faults = Vec::new();
        for f in x
            .faults
            .split('+')
            .filter(|f| *f != "none" && !f.is_empty())
        {
            match Fault::parse(f) {
                Some(f) => faults.push(f),
                None => {
                    eprintln!("{path}: unknown fault '{f}' in '{}'", x.faults);
                    return ExitCode::from(1);
                }
            }
        }
        let prop = match x.property.as_str() {
            "converge" => Prop::Converge,
            "manual" => Prop::Manual,
            other => {
                eprintln!("{path}: unknown property '{other}': converge, manual");
                return ExitCode::from(1);
            }
        };
        let base = Config {
            connections,
            faults: faults.clone(),
            manual: prop == Prop::Manual,
            max_states: cfg.max_states,
            ..Config::default()
        };
        let each: Vec<_> = runs
            .iter()
            .map(|&v| check(&d, &base.with_values(v), prop))
            .collect();
        let verdicts: Vec<_> = each.iter().map(|c| c.verdict).collect();
        let computed = match overall(&verdicts) {
            Overall::Holds => Computed::Holds,
            Overall::Fails => Computed::Fails,
            Overall::Conditional => Computed::Conditional,
            Overall::Inconclusive => Computed::Inconclusive,
        };
        let states = each.iter().map(|c| c.states).sum();
        rows.push(Row {
            prediction: x.clone(),
            computed,
            outcome: outcome(x.verdict, computed),
            states,
        });
    }
    let cmp = Comparison {
        file: path.to_string(),
        sha256: frozen.sha256,
        frozen_at: frozen.at,
        keel: keel::predictions::keel_version(),
        sketch: None,
        rows,
    };
    for u in &uses {
        match p.hypotheses.get(u.key) {
            Some(v) => println!(
                "{}: {} (as the predictions say)",
                u.key,
                if *v { "assumed" } else { "withdrawn" }
            ),
            None => println!("{}", u.line()),
        }
    }
    print!("{}", render(&cmp));
    ExitCode::SUCCESS
}

fn sketch_saga(args: &[String]) -> ExitCode {
    use keel::sketch_saga::{
        Config, Fault, Prop, STEPS, cite_real, real_report, render_real, render_text, search,
    };
    use keel::sourcing::Sources;
    let mut cfg = Config::default();
    let (mut json, mut real) = (false, false);
    let mut sources: Option<Sources> = None;
    let mut extra: Vec<Fault> = Vec::new();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--saga" => {}
            "--json" => json = true,
            "--real" => real = true,
            "--count-in-catch" => cfg.count_in_catch = true,
            "--no-keys" => cfg.keys = false,
            "--attempts" => match it.next().and_then(|v| v.parse::<u8>().ok()) {
                Some(n @ 1..=3) => cfg.attempts = n,
                _ => {
                    eprintln!("--attempts expects 1, 2 or 3\n\n{USAGE}");
                    return ExitCode::from(1);
                }
            },
            "--budget" => match it.next().and_then(|v| v.parse::<u8>().ok()) {
                Some(n @ 1..=2) => cfg.budget = n,
                _ => {
                    eprintln!("--budget expects 1 or 2\n\n{USAGE}");
                    return ExitCode::from(1);
                }
            },
            "--commit" => {
                let Some(list) = it.next() else {
                    eprintln!("--commit expects fails, unknown, or both\n\n{USAGE}");
                    return ExitCode::from(1);
                };
                for c in list.split(',').filter(|c| !c.is_empty()) {
                    match c {
                        "fails" => extra.push(Fault::CommitFails),
                        "unknown" => extra.push(Fault::CommitUnknown),
                        _ => {
                            eprintln!("unknown commit fault '{c}': fails, unknown\n\n{USAGE}");
                            return ExitCode::from(1);
                        }
                    }
                }
            }
            "--delete-fails" => match it.next().map(String::as_str) {
                Some("always") => {
                    cfg.delete_always = true;
                    extra.push(Fault::DeleteFails);
                }
                _ => {
                    eprintln!("--delete-fails expects always\n\n{USAGE}");
                    return ExitCode::from(1);
                }
            },
            "--faults" => {
                let Some(list) = it.next() else {
                    eprintln!("--faults expects a list, or none\n\n{USAGE}");
                    return ExitCode::from(1);
                };
                cfg.faults.clear();
                for f in list.split(',').filter(|f| !f.is_empty() && *f != "none") {
                    match Fault::parse(f) {
                        Some(f) => cfg.faults.push(f),
                        None => {
                            eprintln!(
                                "unknown fault '{f}': crash, refusal, lost-reply, delete-fails, commit-fails, commit-unknown\n\n{USAGE}"
                            );
                            return ExitCode::from(1);
                        }
                    }
                }
            }
            "--sources" => {
                let Some(path) = it.next() else {
                    eprintln!("--sources expects a file\n\n{USAGE}");
                    return ExitCode::from(1);
                };
                match Sources::read(path) {
                    Ok(s) => {
                        let errors = s.validate(&STEPS, &[]);
                        if !errors.is_empty() {
                            eprintln!("{path}:\n  {}", errors.join("\n  "));
                            return ExitCode::from(1);
                        }
                        sources = Some(s);
                    }
                    Err(e) => {
                        eprintln!("{e}");
                        return ExitCode::from(1);
                    }
                }
            }
            "--props" => {
                let Some(list) = it.next() else {
                    eprintln!("--props expects a list\n\n{USAGE}");
                    return ExitCode::from(1);
                };
                cfg.props.clear();
                for p in list.split(',').filter(|p| !p.is_empty()) {
                    match Prop::parse(p) {
                        Some(p) => cfg.props.push(p),
                        None => {
                            eprintln!(
                                "unknown property '{p}': no-orphan, no-loss, at-most-once, created-once, failed-is-clean, no-silent-orphan\n\n{USAGE}"
                            );
                            return ExitCode::from(1);
                        }
                    }
                }
                if cfg.props.is_empty() {
                    eprintln!("--props expects at least one property\n\n{USAGE}");
                    return ExitCode::from(1);
                }
            }
            other => {
                eprintln!("unknown option '{other}' for keel sketch --saga\n\n{USAGE}");
                return ExitCode::from(1);
            }
        }
    }
    for f in extra {
        if !cfg.faults.contains(&f) {
            cfg.faults.push(f);
        }
    }
    if sources.is_some() && !real {
        eprintln!("--sources cites the code of the design as built: it needs --real\n\n{USAGE}");
        return ExitCode::from(1);
    }
    if real {
        // The design as built counts an attempt in its catch.
        cfg.count_in_catch = true;
        let mut r = real_report(&cfg);
        if let Some(s) = &sources {
            cite_real(&mut r, s);
        }
        if json {
            println!("{}", serde_json::to_string_pretty(&r).unwrap());
        } else {
            if let Some(s) = &sources {
                if !s.about.is_empty() {
                    println!("Sources: {}", s.about);
                }
                let missing = s.unsourced_steps(&STEPS);
                if !missing.is_empty() {
                    println!(
                        "Kinds of step with no source ({} of {}): {}",
                        missing.len(),
                        STEPS.len(),
                        missing.join(", ")
                    );
                }
            }
            print!("{}", render_real(&r));
        }
        return ExitCode::SUCCESS;
    }
    let r = search(&cfg);
    if json {
        println!("{}", serde_json::to_string_pretty(&r).unwrap());
    } else {
        print!("{}", render_text(&r));
    }
    ExitCode::SUCCESS
}
