//! Inventory of effects. First the known-answer test: a small C# program written for it,
//! whose effects, links and states were written by hand and frozen with their SHA-256
//! before the reader or the classification existed. It is not a prediction.
//!
//! These tests read the inventories committed beside the programs and need no .NET. That
//! the reader still writes the same ones is checked by `tools/csharp-effects/check.sh`.

use keel::effects::{Inventory, Links, Report, State, catalogued, none_patterns, render, report};
use keel::predictions::{freeze_path, hex, sha256};
use keel::sketch_file::{Sketch, compile};
use keel::sketch_replay::model;
use keel::sourcing::{CitationState, git_show};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const DIR: &str = "tests/fixtures/effects";
const SKETCH: &str = "docs/sketches/account.sketch.json";
const MAP: &str = "docs/sketches/account.map.json";
const AUDIT: &str = "AccountHandler.CreateAsync > RemoteAccounts.AuditAsync#1 > RemoteAccounts.SendAsync#1 > HttpClient.SendAsync#1";
const COUNTER: &str = "AccountHandler.CreateAsync > UdpCounters.Add#1 > UdpClient.Send#1";

fn read(path: &str) -> String {
    std::fs::read_to_string(path).unwrap_or_else(|e| panic!("{path}: {e}"))
}

fn parsed(path: &str) -> Value {
    serde_json::from_str(&read(path)).unwrap()
}

fn sketch() -> Sketch {
    compile(&read(SKETCH)).unwrap()
}

fn links_json() -> Value {
    parsed(&format!("{DIR}/accounts.links.json"))
}

fn inventory_json() -> Value {
    parsed(&format!("{DIR}/accounts.effects.json"))
}

/// The report of the accounts program, from links and an inventory that a test may change.
fn run(links: &Value, inventory: &Value) -> Report {
    let sk = sketch();
    let links = Links::parse(&links.to_string(), &sk).unwrap_or_else(|e| panic!("{e:?}"));
    let inventory = Inventory::parse(&inventory.to_string()).unwrap();
    let m = model(&read(SKETCH), &read(MAP)).unwrap();
    report(&read(SKETCH), &sk, &links, &inventory, Some(&m), None)
}

fn state_of(r: &Report, id: &str) -> State {
    r.effects.iter().find(|e| e.id == id).unwrap().state
}

// ---------------------------------------------------------------- the known answers

/// The expected answers, after checking that neither they nor what they rest on changed.
fn expected() -> Value {
    let path = format!("{DIR}/expected.json");
    let text = read(&path);
    let record = read(&freeze_path(&path));
    assert!(
        record.starts_with(&hex(&sha256(text.as_bytes()))),
        "{path} changed after it was frozen"
    );
    let v: Value = serde_json::from_str(&text).unwrap();
    for (file, hash) in v["sha256"].as_object().unwrap() {
        let now = hex(&sha256(&std::fs::read(file).unwrap()));
        assert_eq!(now, hash.as_str().unwrap(), "{file} changed");
    }
    v
}

#[test]
fn the_accounts_program_has_the_frozen_effects() {
    let want = expected();
    let r = run(&links_json(), &inventory_json());
    let got: Vec<Value> = r
        .effects
        .iter()
        .map(|e| {
            json!({
                "id": e.id, "kind": e.kind, "source": e.source, "line": e.line,
                "quote": e.quote, "state": e.state, "steps": e.steps, "record": e.record,
            })
        })
        .collect();
    assert_eq!(json!(got), want["effects"]);
    assert_eq!(json!(r.steps_without_effect), want["steps_without_effect"]);
    assert_eq!(r.entries, [want["entry"].as_str().unwrap()]);
    let unreached: Vec<Value> = r
        .not_reached
        .iter()
        .map(|n| json!({"member": n.member, "source": n.source, "kinds": n.kinds}))
        .collect();
    assert_eq!(json!(unreached), want["not_reached"]);
    assert_eq!(r.events_without_effect.as_deref(), Some(&[][..]));
    assert!(!r.settled());
}

/// The known blind spot: the program makes a write that the inventory cannot show, and
/// nothing in the report names it.
#[test]
fn a_write_inside_a_stored_procedure_is_never_shown() {
    let hidden = &expected()["never_shown"][0];
    let text = hidden["text"].as_str().unwrap();
    assert!(read(&format!("{DIR}/accounts/sql/save_account.sql")).contains(text));
    let r = run(&links_json(), &inventory_json());
    assert!(!serde_json::to_string(&r).unwrap().contains(text));
    assert!(!render(&r).contains(text));
}

/// The lines of an expected list, comments and the spaces at the end left out.
fn expected_list(name: &str) -> Vec<String> {
    let list = read(&format!("{DIR}/{name}.expected.txt"));
    let lines = list.lines().filter(|l| !l.starts_with('#'));
    lines.map(|l| l.trim_end().to_string()).collect()
}

/// The calls of an inventory and the methods not reached, as an expected list writes them.
fn listed(v: &Value, flags: &[&str]) -> Vec<String> {
    let mut got: Vec<String> = Vec::new();
    for c in v["calls"].as_array().unwrap() {
        let flags: Vec<&str> = flags
            .iter()
            .copied()
            .filter(|f| c.get(f).is_some())
            .collect();
        got.push(format!(
            "{} | {} | {} | {}",
            c["form"].as_str().unwrap(),
            c["id"].as_str().unwrap(),
            c["callee"].as_str().unwrap(),
            flags.join(" ")
        ));
    }
    for n in v["not_reached"].as_array().unwrap() {
        for c in n["callees"].as_array().unwrap() {
            let member = n["member"].as_str().unwrap();
            got.push(format!(
                "not reached | {member} | {} |",
                c.as_str().unwrap()
            ));
        }
    }
    got.iter().map(|l| l.trim_end().to_string()).collect()
}

#[test]
fn the_reader_lists_what_no_parenthesis_shows() {
    let v = parsed(&format!("{DIR}/constructs.effects.json"));
    let got = listed(&v, &["loop", "unresolved"]);
    assert_eq!(got, expected_list("constructs"));
}

/// The links file that decides nothing.
fn no_links() -> Value {
    json!({"format": 1, "sketch": "account", "links": [], "outside": []})
}

/// A layered program: bodies no class can run, one body on many paths, a helper that retries
/// what it is given, dynamic arguments, events sent through a mediator.
#[test]
fn the_reader_and_the_report_follow_a_layered_program() {
    let v = parsed(&format!("{DIR}/layers.effects.json"));
    let flags = ["loop", "unresolved", "read_elsewhere", "approximate"];
    let mut got = listed(&v, &flags);
    // After the flags, the calls that receive the function each call is written in.
    for (line, c) in got.iter_mut().zip(v["calls"].as_array().unwrap()) {
        let given: Vec<&str> = match c.get("given_to") {
            Some(g) => g
                .as_array()
                .unwrap()
                .iter()
                .filter_map(Value::as_str)
                .collect(),
            None => Vec::new(),
        };
        *line = format!("{line} | {}", given.join(", "));
        *line = line.trim_end().to_string();
    }
    let left = v["not_followed"].as_array().unwrap().iter();
    let left: Vec<String> = left
        .map(|n| format!("not followed | {}", n["member"].as_str().unwrap()))
        .collect();
    let calls = v["calls"].as_array().unwrap().len();
    got.splice(calls..calls, left);

    let r = run(&no_links(), &v);
    let mut at: Vec<(&str, &str, usize)> = Vec::new();
    for e in &r.effects {
        match at.iter_mut().find(|(_, p, _)| *p == e.place) {
            Some((_, _, n)) => *n += 1,
            None => at.push((&e.kind, &e.place, 1)),
        }
    }
    let places = at
        .iter()
        .map(|(k, p, n)| format!("place | {k} | {n} | {p}"));
    got.extend(places);
    assert_eq!(got, expected_list("layers"));
    // What is left to decide is one line for each of these places.
    assert_eq!(r.to_decide.len(), at.len());
}

/// Requests, streams and events that a mediator takes to the classes that handle them, with what
/// makes a path doubtful.
#[test]
fn the_reader_takes_a_request_to_its_handler() {
    assert_eq!(listed_with_why("books"), expected_list("books"));
}

/// MediatR 8 declares the sends on `IMediator`, and its base classes call the handler's method. A
/// bus written around it leads each command to its own handler.
#[test]
fn a_bus_leads_each_command_to_its_own_handler() {
    assert_eq!(listed_with_why("buses"), expected_list("buses"));
}

/// The class of a WCF proxy is made when the program runs: the only implementation read may be the
/// very method that calls the proxy. Neither this call nor one that only leads round disappears.
#[test]
fn a_call_that_leads_back_to_itself_is_not_lost() {
    assert_eq!(listed_with_why("couriers"), expected_list("couriers"));
    let v = parsed(&format!("{DIR}/couriers.effects.json"));
    let r = run(&no_links(), &v);
    let kinds: Vec<&str> = r
        .effects
        .iter()
        .filter(|e| e.id.ends_with("IOrders.CreateAsync#1"))
        .map(|e| e.kind.as_str())
        .collect();
    assert_eq!(kinds, ["http"]);
}

/// The lines of an inventory with the request a call is, or what makes it doubtful.
fn listed_with_why(program: &str) -> Vec<String> {
    let v = parsed(&format!("{DIR}/{program}.effects.json"));
    let mut got = listed(&v, &[]);
    for (line, c) in got.iter_mut().zip(v["calls"].as_array().unwrap()) {
        let why = ["request", "unresolved", "approximate"].iter();
        if let Some(why) = why.filter_map(|f| c.get(*f)).next() {
            *line = format!("{line} {}", why.as_str().unwrap());
        }
    }
    got
}

/// The texts of a list in an inventory, joined; empty when it is absent.
fn joined(v: &Value) -> String {
    let texts = v.as_array().into_iter().flatten().filter_map(Value::as_str);
    texts.collect::<Vec<_>>().join(", ")
}

/// A program whose calls lead to code that the reader cannot find by itself: requests that a
/// library sends from an attribute, and methods chosen when the program runs, which a file
/// declares.
#[test]
fn the_reader_and_the_report_know_calls_without_code() {
    let v = parsed(&format!("{DIR}/parcels.effects.json"));
    let r = run(&no_links(), &v);
    let mut got: Vec<String> = Vec::new();
    for c in v["calls"].as_array().unwrap() {
        let id = c["id"].as_str().unwrap();
        let effect = r.effects.iter().find(|e| e.id == id);
        let mut says = Vec::new();
        if let Some(request) = c.get("request") {
            says.push(format!("request: {}", request.as_str().unwrap()));
        }
        for flag in ["unresolved", "loop"] {
            if c.get(flag).is_some() {
                says.push(flag.to_string());
            }
        }
        for (field, label) in [("leads_to", "leads to"), ("through", "through")] {
            if c.get(field).is_some() {
                says.push(format!("{label}: {}", joined(&c[field])));
            }
        }
        got.push(format!(
            "{} | {id} | {} | {}",
            c["form"].as_str().unwrap(),
            effect.map_or("none", |e| &e.kind),
            says.join("; ")
        ));
    }
    for n in v["not_reached"].as_array().unwrap() {
        for c in n["callees"].as_array().unwrap() {
            let member = n["member"].as_str().unwrap();
            got.push(format!(
                "not reached | {member} | {} |",
                c.as_str().unwrap()
            ));
        }
    }
    for d in v["declared"].as_array().into_iter().flatten() {
        let from = d
            .get("from")
            .map(|f| format!(" from {}", f.as_str().unwrap()));
        let stale = d
            .get("stale")
            .map(|s| format!("stale: {}", s.as_str().unwrap()));
        got.push(format!(
            "declared | {}{} | {} | {}",
            d["place"].as_str().unwrap(),
            from.unwrap_or_default(),
            joined(&d["to"]),
            stale.unwrap_or_default()
        ));
    }
    let got: Vec<&str> = got.iter().map(|l| l.trim_end()).collect();
    assert_eq!(got, expected_list("parcels"));
    let shown = render(&r);
    assert!(
        shown.contains("      request: DELETE /parcels/{id}\n"),
        "{shown}"
    );
}

/// A declaration adds paths and hides nothing: the call it is about stays to decide, what it
/// leads to says that it comes from there, and one that matches no call is stale.
#[test]
fn a_declared_call_is_a_claim_that_shows() {
    let mut v = parsed(&format!("{DIR}/parcels.effects.json"));
    let r = run(&no_links(), &v);
    let place = "Parcels.Board.AnnounceAsync > ?HearAsync#1";
    let call = r.effects.iter().find(|e| e.place == place).unwrap();
    assert_eq!((call.state, call.leads_to.len()), (State::Undecided, 3));
    let asked = "Parcels.Mail.HearAsync > IParcelsApi.FindAsync#1";
    let through: Vec<&[String]> = r
        .effects
        .iter()
        .filter(|e| e.place == asked)
        .map(|e| e.through.as_slice())
        .collect();
    assert_eq!(through, [&[place.to_string()][..], &[]]);
    assert_eq!(r.stale.len(), 3, "{:?}", r.stale);

    let shown = render(&r);
    for want in [
        "  5 effects reached through a declared call: a claim, not read in the code\n",
        "      declared to lead to: Parcels.Sorter.Start on 1 of 2 paths\n",
        "      declared to lead to: Parcels.Sorter.Stop on 1 of 2 paths\n",
        &format!("      through a declared call: {place} on 1 of 2 paths\n"),
        "  Parcels.Machines.Run > MethodBase.Invoke#1, from Parcels.Machines.Start: Parcels.Sorter.Start (the only machine there is)\n",
        "  Parcels.Board.WhisperAsync > ?HearAsync#1, declared to lead to Parcels.Night.HearAsync: no call listed from these entries has this place\n",
    ] {
        assert!(shown.contains(want), "no {want:?} in\n{shown}");
    }

    // Everything decided, a stale declaration still asks for a look.
    let mut links = no_links();
    for d in &r.to_decide {
        let mut d = json!(d);
        d["steps"] = json!(["handler.end"]);
        links["links"].as_array_mut().unwrap().push(d);
    }
    let decided = run(&links, &v);
    assert_eq!((decided.undecided, decided.changed), (0, 0));
    assert!(!decided.settled());
    let all = v["declared"].as_array_mut().unwrap();
    all.retain(|d| d.get("stale").is_none());
    assert!(run(&links, &v).settled());

    // A path that says it goes through a call must have this call beside it.
    v["calls"]
        .as_array_mut()
        .unwrap()
        .retain(|c| c["place"] != place);
    let e = Inventory::parse(&v.to_string()).unwrap_err();
    assert!(
        e.contains(&format!("no call has the place '{place}'")),
        "{e}"
    );
}

/// The mark follows the function given, not the method that is called: the same request is
/// repeated on one path and not on another.
#[test]
fn a_call_in_a_function_given_to_a_retry_says_which() {
    let v = parsed(&format!("{DIR}/layers.effects.json"));
    let r = run(&no_links(), &v);
    let by = |id: &str| -> Vec<String> {
        let e = r.effects.iter().find(|e| e.id == id).unwrap();
        e.retried_by.clone()
    };
    let retry = "Polly.ResiliencePipeline.ExecuteAsync at src/Layers.App/Steps.cs:9";
    let order =
        |n: usize| format!("Flow.Retries > HttpShop.OrderAsync#{n} > HttpClient.PostAsync#1");
    assert_eq!(by(&order(1)), [retry]);
    assert!(by(&order(3)).is_empty(), "a helper that does not retry");
    assert!(by(&order(4)).is_empty(), "a call outside any function");
    let shown = render(&r);
    // The paths that a retry repeats are told apart from the others.
    let post: Vec<&str> = shown
        .split("\n  http ")
        .filter(|g| g.contains("place: Layers.HttpShop.OrderAsync > "))
        .collect();
    assert_eq!(post.len(), 2, "{shown}");
    assert!(post[0].contains("2 of the 5 paths that lead here; the others: 3 undecided"));
    assert!(post[0].contains(&format!("retried by: {retry}")));
    assert!(post[1].contains("3 of the 5 paths that lead here; the others: 2 undecided"));
    assert!(!post[1].contains("retried by"), "{}", post[1]);
    let alone = "approximate: sent as Unheard, and no project read handles it";
    assert!(shown.contains(alone), "{shown}");
    let guess = "approximate: sent as IDomainEvent; the flow builds OrderPlaced on 1 of 2 paths";
    assert!(shown.contains(guess), "{shown}");
    assert!(shown.contains("not followed, though a call of the flow may run it"));

    let mut v = v.clone();
    v["calls"][11]["given_to"] = json!(["Layers.Gone > X.Run#1"]);
    let e = Inventory::parse(&v.to_string()).unwrap_err();
    assert!(
        e.contains("no call has the place 'Layers.Gone > X.Run#1'"),
        "{e}"
    );
}

// ---------------------------------------------------------------- the decisions

#[test]
fn a_link_removed_leaves_its_effect_undecided() {
    let mut links = links_json();
    let gone = links["links"].as_array_mut().unwrap().remove(4);
    let r = run(&links, &inventory_json());
    let id = gone["effect"].as_str().unwrap();
    assert_eq!(state_of(&r, id), State::Undecided);
    assert_eq!(r.undecided, 3);
    // The other read still gives `remote.found`; the two steps of this one have no effect.
    assert_eq!(
        r.steps_without_effect,
        ["handler.find_again", "remote.absent_again"]
    );
    let left = r.to_decide.iter().map(|d| d.effect.as_deref().unwrap());
    let left: Vec<&str> = left.collect();
    assert_eq!(left, [id, AUDIT, COUNTER]);
}

#[test]
fn a_call_removed_from_the_code_leaves_a_stale_link() {
    let mut inventory = inventory_json();
    let calls = inventory["calls"].as_array_mut().unwrap();
    let save =
        "AccountHandler.CreateAsync > AccountStore.SaveAsync#1 > DbCommand.ExecuteNonQueryAsync#1";
    calls.retain(|c| c["id"] != save);
    let r = run(&links_json(), &inventory);
    assert_eq!(r.stale, [save]);
    assert_eq!(
        r.steps_without_effect,
        ["handler.save", "store.saved"],
        "steps whose code is gone"
    );
    assert!(render(&r).contains("STALE"));
}

#[test]
fn moved_lines_change_nothing_and_a_changed_call_must_be_looked_at_again() {
    let mut inventory = inventory_json();
    for c in inventory["calls"].as_array_mut().unwrap() {
        c["line"] = json!(c["line"].as_u64().unwrap() + 10);
    }
    let r = run(&links_json(), &inventory);
    assert_eq!((r.linked, r.changed, r.undecided), (7, 0, 2));

    let save = inventory["calls"].as_array_mut().unwrap();
    let save = save.iter_mut().find(|c| {
        let id = c["id"].as_str().unwrap();
        id.ends_with("ExecuteNonQueryAsync#1")
    });
    save.unwrap()["quote"] = json!("command.ExecuteNonQueryAsync()");
    let r = run(&links_json(), &inventory);
    assert_eq!((r.linked, r.changed), (6, 1));
    assert!(render(&r).contains("decided when it read: command.ExecuteNonQueryAsync(stop)"));
}

#[test]
fn an_effect_is_set_aside_with_a_reason_and_a_name_covers_unknown_calls_only() {
    let mut links = links_json();
    links["outside"] = json!([
        {"effect": AUDIT, "quote": "http.SendAsync(request, stop)", "why": "nobody reads the audit back"},
        {"callee": "System.Net.*", "why": "counters"}
    ]);
    let r = run(&links, &inventory_json());
    assert_eq!(state_of(&r, AUDIT), State::Outside);
    assert_eq!(state_of(&r, COUNTER), State::Outside);
    assert!(r.settled());
    // The audit alone removed: it has a kind, so `System.Net.*` does not cover it.
    links["outside"].as_array_mut().unwrap().remove(0);
    let r = run(&links, &inventory_json());
    assert_eq!(state_of(&r, AUDIT), State::Undecided);
    assert_eq!(state_of(&r, COUNTER), State::Outside);
    // A name that covers nothing is stale.
    links["outside"][0]["callee"] = json!("Acme.*");
    let r = run(&links, &inventory_json());
    assert_eq!(r.stale.len(), 1);
    assert!(r.stale[0].starts_with("Acme.*"));
}

/// The person who decides may know more than the catalogue.
#[test]
fn a_call_the_catalogue_leaves_out_can_be_linked() {
    let id = "AccountHandler.CreateAsync > AccountStore.SaveAsync#1 > DbDataSource.OpenConnectionAsync#1";
    let mut links = links_json();
    links["links"].as_array_mut().unwrap().push(json!({
        "effect": id, "quote": "database.OpenConnectionAsync(stop)", "steps": ["store.refused"]
    }));
    let r = run(&links, &inventory_json());
    assert_eq!(state_of(&r, id), State::Linked);
    assert_eq!(r.effects.len(), 10);
}

#[test]
fn the_links_file_is_checked() {
    let errors = |change: &dyn Fn(&mut Value)| -> String {
        let mut links = links_json();
        change(&mut links);
        match Links::parse(&links.to_string(), &sketch()) {
            Ok(_) => String::new(),
            Err(e) => e.iter().map(|e| format!("{e}\n")).collect(),
        }
    };
    assert_eq!(errors(&|_| {}), "");
    type Change<'a> = &'a dyn Fn(&mut Value);
    let cases: [(Change, &str); 12] = [
        (&|l| l["format"] = json!(2), "format: 2 is not 1"),
        (
            &|l| l["sketch"] = json!("presence"),
            "links for 'presence', not for 'account'",
        ),
        (
            &|l| l["links"][1]["steps"][0] = json!("handler.look"),
            "links[1].steps[0]: the sketch has no step 'handler.look'",
        ),
        (
            &|l| l["links"][1]["steps"][1] = json!("handler.find"),
            "links[1].steps[1]: step 'handler.find' given twice",
        ),
        (
            &|l| l["links"][1]["steps"] = json!([]),
            "links[1].steps: no step",
        ),
        (
            &|l| {
                let twice = l["links"][1]["effect"].clone();
                l["outside"] = json!([{"effect": twice, "quote": "x", "why": "y"}]);
            },
            "decided twice",
        ),
        (
            &|l| l["outside"] = json!([{"effect": AUDIT, "quote": "x", "why": " "}]),
            "outside[0].why: no reason given",
        ),
        (
            &|l| l["outside"] = json!([{"effect": AUDIT, "callee": "x", "why": "y"}]),
            "outside[0]: takes an effect and its quote, a place",
        ),
        (
            &|l| l["links"][1]["place"] = json!("Accounts.App.RemoteAccounts.SendAsync"),
            "links[1]: takes an effect, or a place and its number of paths",
        ),
        (
            &|l| l["outside"] = json!([{"place": "x", "quote": "y", "why": "z"}]),
            "outside[0]: takes an effect and its quote, a place",
        ),
        (
            &|l| {
                let one = json!({"place": "x", "paths": 2, "quote": "y", "why": "z"});
                l["outside"] = json!([one, one]);
            },
            "outside[1].place: place 'x' decided twice",
        ),
        (
            &|l| l["outside"] = json!([{"callee": "*", "why": "all of it"}]),
            "outside[0].callee: a callee starts with a name, not with *",
        ),
    ];
    for (change, want) in cases {
        let got = errors(change);
        assert!(got.contains(want), "{want}\n{got}");
    }
}

// ---------------------------------------------------------------- the places

const SEND: &str = "Accounts.App.RemoteAccounts.SendAsync > HttpClient.SendAsync#1";

/// The links of the accounts program with one decision for the request that three methods and
/// the audit share, in place of the three on their paths.
fn links_by_place(paths: usize) -> Value {
    let mut links = links_json();
    let all = links["links"].as_array_mut().unwrap();
    all.retain(|l| !l["effect"].as_str().unwrap().ends_with("SendAsync#1"));
    all.push(json!({
        "place": SEND, "paths": paths, "quote": "http.SendAsync(request, stop)",
        "steps": ["handler.find", "handler.create"]
    }));
    links
}

/// One decision for a shared request covers the audit nobody modelled. The number of paths is
/// what shows it: someone who knew of three is told of the fourth.
#[test]
fn a_place_is_decided_for_the_number_of_paths_that_lead_to_it() {
    let r = run(&links_by_place(4), &inventory_json());
    assert_eq!((r.linked, r.changed, r.undecided), (8, 0, 1));
    assert_eq!(state_of(&r, AUDIT), State::Linked);

    let r = run(&links_by_place(3), &inventory_json());
    assert_eq!((r.linked, r.changed, r.undecided), (4, 4, 1));
    assert_eq!(state_of(&r, AUDIT), State::Changed);
    let shown = render(&r);
    assert!(shown.contains("4 paths lead here"), "{shown}");
    assert!(shown.contains("decided for 3 paths"), "{shown}");
}

#[test]
fn a_decision_on_a_path_comes_before_the_one_on_its_place() {
    let mut links = links_by_place(4);
    links["outside"] = json!([{
        "effect": AUDIT, "quote": "http.SendAsync(request, stop)", "why": "nobody reads the audit back"
    }]);
    let r = run(&links, &inventory_json());
    assert_eq!(state_of(&r, AUDIT), State::Outside);
    assert_eq!((r.linked, r.outside, r.undecided), (7, 1, 1));
    // One place, two states: told apart, each with what the other is.
    let shown = render(&r);
    let linked = "3 of the 4 paths that lead here; the others: 1 set aside";
    let aside = "1 of the 4 paths that lead here; the others: 3 linked";
    assert!(shown.contains(linked) && shown.contains(aside), "{shown}");
}

#[test]
fn a_place_that_is_gone_or_that_changed_shows() {
    let mut links = links_by_place(4);
    let last = links["links"].as_array().unwrap().len() - 1;
    links["links"][last]["quote"] = json!("http.SendAsync(request)");
    let r = run(&links, &inventory_json());
    assert_eq!((r.linked, r.changed), (4, 4));
    links["links"][last]["place"] =
        json!("Accounts.App.RemoteAccounts.Gone > HttpClient.SendAsync#1");
    let r = run(&links, &inventory_json());
    assert_eq!(
        r.stale,
        ["Accounts.App.RemoteAccounts.Gone > HttpClient.SendAsync#1"]
    );
    assert_eq!(state_of(&r, AUDIT), State::Undecided);

    // Every path decided on its own: the decision on the place says nothing.
    let mut links = links_json();
    links["outside"] = json!([
        {"effect": AUDIT, "quote": "http.SendAsync(request, stop)", "why": "audit"},
        {"place": SEND, "paths": 4, "quote": "http.SendAsync(request, stop)", "why": "audit"}
    ]);
    let r = run(&links, &inventory_json());
    assert_eq!(
        r.stale,
        [format!("{SEND} (every path to it is decided on its own)")]
    );
}

/// With no decision at all, what is left is one line per place. What it gives can be completed
/// and put in the links file as it is.
#[test]
fn what_is_left_to_decide_comes_by_place() {
    let none = no_links();
    let r = run(&none, &inventory_json());
    assert_eq!((r.undecided, r.places, r.places_undecided), (9, 6, 6));
    let mut links = none.clone();
    for d in &r.to_decide {
        let mut d = json!(d);
        d["steps"] = json!(["handler.end"]);
        links["links"].as_array_mut().unwrap().push(d);
    }
    assert_eq!(links["links"].as_array().unwrap().len(), 6);
    assert_eq!(links["links"][1]["paths"], json!(4));
    let r = run(&links, &inventory_json());
    assert_eq!((r.linked, r.undecided, r.changed), (9, 0, 0));
    assert!(r.settled());
}

#[test]
fn an_inventory_that_says_nothing_or_repeats_itself_is_refused() {
    let mut v = inventory_json();
    let first = v["calls"][0].clone();
    v["calls"].as_array_mut().unwrap().push(first);
    let e = Inventory::parse(&v.to_string()).unwrap_err();
    assert!(e.contains("given twice"), "{e}");
    // One name for two calls would decide both, unseen.
    let mut v = inventory_json();
    v["calls"][2]["place"] = v["calls"][1]["place"].clone();
    let e = Inventory::parse(&v.to_string()).unwrap_err();
    assert!(e.contains("is given to two calls of the code"), "{e}");
    v["calls"] = json!([]);
    let e = Inventory::parse(&v.to_string()).unwrap_err();
    assert!(e.contains("no entry"), "{e}");
}

// ---------------------------------------------------------------- the catalogue

/// A `none` that is too wide hides an effect, so a pattern may cover a family only in the
/// base library.
#[test]
fn outside_the_base_library_none_names_one_method_at_a_time() {
    for p in none_patterns() {
        assert!(!p.contains('*') || p.starts_with("System."), "{p}");
        assert!(!p.starts_with('*'), "{p}");
    }
}

#[test]
fn the_most_precise_pattern_wins() {
    let ef = "Microsoft.EntityFrameworkCore.EntityFrameworkQueryableExtensions";
    for (callee, want) in [
        (format!("{ef}.ToListAsync"), Some("db.read")),
        (format!("{ef}.ExecuteUpdateAsync"), Some("db.write")),
        (format!("{ef}.AsNoTracking"), Some("none")),
        (format!("{ef}.SomethingNew"), None),
        ("Dapper.SqlMapper.ExecuteAsync".into(), Some("db.write")),
        (
            "Dapper.SqlMapper.ExecuteScalarAsync".into(),
            Some("db.read"),
        ),
        ("System.Linq.Queryable.Where".into(), Some("none")),
        (
            "System.ServiceModel.ChannelFactory.CreateChannel".into(),
            Some("none"),
        ),
        (
            "System.Linq.Queryable.FirstOrDefault".into(),
            Some("db.read"),
        ),
        (
            "System.Threading.CancellationTokenSource.CancelAfter".into(),
            Some("timer"),
        ),
        (
            "System.Threading.CancellationTokenSource.Cancel".into(),
            Some("none"),
        ),
        ("System.IO.Path.GetTempFileName".into(), Some("file")),
        ("System.IO.Path.Combine".into(), Some("none")),
        ("System.IO.Stream.Write".into(), None),
        (
            "System.Collections.Concurrent.ConcurrentDictionary.TryAdd".into(),
            Some("memory"),
        ),
        // Whoever gives the sequence decides what reading it does.
        (
            "System.Collections.Generic.IAsyncEnumerable.GetAsyncEnumerator".into(),
            None,
        ),
        ("System.Func.Invoke".into(), None),
        (
            "Microsoft.Extensions.Logging.LoggerExtensions.LogInformation".into(),
            None,
        ),
        ("MediatR.ISender.Send".into(), None),
        // It begins to follow a new row; saving is another call.
        (
            "Microsoft.EntityFrameworkCore.DbSet.AddAsync".into(),
            Some("none"),
        ),
        (
            "FluentValidation.Results.ValidationFailure.new".into(),
            Some("none"),
        ),
        (
            "Microsoft.Extensions.Caching.Distributed.DistributedCacheEntryExtensions.SetAbsoluteExpiration".into(),
            Some("none"),
        ),
        // They run code that is not read there.
        (
            "Microsoft.Extensions.Caching.Memory.MemoryCacheEntryExtensions.RegisterPostEvictionCallback".into(),
            None,
        ),
        (
            "Microsoft.EntityFrameworkCore.ExecutionStrategyExtensions.ExecuteAsync".into(),
            None,
        ),
        ("System.Reflection.MethodBase.Invoke".into(), None),
        ("AutoMapper.IMapperBase.Map".into(), None),
        (
            "Microsoft.AspNetCore.Identity.UserManager.FindByIdAsync".into(),
            None,
        ),
        (
            "System.ArgumentNullException.ThrowIfNull".into(),
            Some("none"),
        ),
    ] {
        assert_eq!(catalogued(&callee), want, "{callee}");
    }
}

/// A database driver overrides the base library's command: its write is a write. What does
/// nothing in the base library may do something in a driver.
#[test]
fn a_method_is_known_by_what_it_overrides_but_never_as_harmless() {
    let kind = |callee: &str, overrides: Value| {
        let mut v = inventory_json();
        let c = v["calls"].as_array_mut().unwrap();
        let c = c.iter_mut().find(|c| c["id"] == COUNTER).unwrap();
        c["callee"] = json!(callee);
        c["overrides"] = overrides;
        let r = run(&links_json(), &v);
        r.effects
            .iter()
            .find(|e| e.id == COUNTER)
            .unwrap()
            .kind
            .clone()
    };
    let write = json!(["System.Data.Common.DbCommand.ExecuteNonQuery"]);
    assert_eq!(
        kind("Acme.Data.AcmeCommand.ExecuteNonQuery", write),
        "db.write"
    );
    let open = json!(["System.Data.Common.DbConnection.Open"]);
    assert_eq!(kind("Acme.Data.AcmeConnection.Open", open), "unknown");
}

// ---------------------------------------------------------------- the command

fn keel(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_keel"))
        .args(args)
        .output()
        .expect("keel runs")
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).replace("\r\n", "\n")
}

fn temp_dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("keel-effects-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap() {
        let e = e.unwrap();
        let target = to.join(e.file_name());
        if e.file_type().unwrap().is_dir() {
            copy_dir(&e.path(), &target);
        } else {
            std::fs::copy(e.path(), target).unwrap();
        }
    }
}

/// A repository that holds the accounts program in one commit, tagged `v1`.
fn accounts_repo(root: &Path) -> PathBuf {
    let dir = root.join("accounts");
    copy_dir(&Path::new(DIR).join("accounts"), &dir);
    let options = [
        "core.autocrlf=false",
        "user.name=Keel tests",
        "user.email=tests@example.invalid",
        "commit.gpgsign=false",
        "tag.gpgsign=false",
    ];
    for args in [
        &["init", "-q"][..],
        &["add", "-A"],
        &["commit", "-q", "-m", "demo"],
        &["tag", "v1"],
    ] {
        let mut git = Command::new("git");
        git.arg("-C").arg(&dir);
        for o in options {
            git.args(["-c", o]);
        }
        let out = git.args(args).output().expect("git runs");
        assert!(out.status.success(), "git {args:?}: {}", text(&out.stderr));
    }
    dir
}

#[test]
fn every_quote_is_read_again_at_the_commit() {
    let tmp = temp_dir("citations");
    let repo = accounts_repo(&tmp);
    let sk = sketch();
    let links = Links::parse(&links_json().to_string(), &sk).unwrap();
    let check = |inventory: &Value| {
        let inventory = Inventory::parse(&inventory.to_string()).unwrap();
        let mut show = |rev: &str, path: &str| git_show(&repo, rev, path);
        report(
            &read(SKETCH),
            &sk,
            &links,
            &inventory,
            None,
            Some(&mut show),
        )
    };
    let mut inventory = inventory_json();
    let r = check(&inventory);
    assert!(
        r.effects
            .iter()
            .all(|e| e.citation == Some(CitationState::Found))
    );
    inventory["calls"][0]["line"] = json!(1);
    inventory["commit"] = json!("v1");
    let r = check(&inventory);
    assert_eq!(r.effects[0].citation, Some(CitationState::Elsewhere));
    inventory["commit"] = json!("v2");
    let r = check(&inventory);
    assert_eq!(r.effects[1].citation, Some(CitationState::Unreadable));
    std::fs::remove_dir_all(&tmp).unwrap();
}

#[test]
fn the_command_says_what_is_left_to_decide() {
    let tmp = temp_dir("command");
    let repo = accounts_repo(&tmp).display().to_string();
    let links = format!("{DIR}/accounts.links.json");
    let effects = format!("{DIR}/accounts.effects.json");
    let base = ["sketch", "effects", SKETCH, &links, &effects];

    let out = keel(&[&base[..], &[&repo, "--map", MAP]].concat());
    let shown = text(&out.stdout);
    assert_eq!(
        out.status.code(),
        expected()["exit_code"].as_i64().map(|c| c as i32),
        "{}",
        text(&out.stderr)
    );
    for want in [
        "9 effects, 7 linked, 0 set aside, 2 undecided",
        "UNDECIDED: link each one to steps, or set it aside with a reason",
        AUDIT,
        "record here: FIND, FIND.reply",
        "citations: each quote found in its lines at v1",
        "Nothing undecided does not prove that the model is complete",
    ] {
        assert!(shown.contains(want), "{want}\n{shown}");
    }
    assert!(!shown.contains("VERIFIED"), "{shown}");
    // No local path in what may be pasted elsewhere.
    assert!(!shown.contains(&repo), "{shown}");

    let out = keel(&[&base[..], &["--json"]].concat());
    let v: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["undecided"], json!(2));
    assert_eq!(v["citations_checked"], json!(false));
    assert_eq!(
        v["to_decide"][0],
        json!({"effect": AUDIT, "quote": "http.SendAsync(request, stop)", "steps": []})
    );

    let mut decided = links_json();
    decided["outside"] = json!([
        {"effect": AUDIT, "quote": "http.SendAsync(request, stop)", "why": "nobody reads the audit back"},
        {"callee": "System.Net.Sockets.UdpClient.Send", "why": "counters"}
    ]);
    let file = tmp.join("links.json");
    std::fs::write(&file, decided.to_string()).unwrap();
    let file = file.display().to_string();
    let out = keel(&["sketch", "effects", SKETCH, &file, &effects, &repo]);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stdout));

    for args in [
        &["sketch", "effects", SKETCH, &links][..],
        &["sketch", "effects", SKETCH, &links, &links],
        &["sketch", "effects", SKETCH, &links, "missing.json"],
        &[&base[..], &["--map"]].concat(),
        &[&base[..], &["--maps", MAP]].concat(),
    ] {
        let out = keel(args);
        assert_eq!(out.status.code(), Some(1), "{args:?}");
        assert!(!out.stderr.is_empty(), "{args:?}");
    }
    std::fs::remove_dir_all(&tmp).unwrap();
}
