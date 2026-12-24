//! The order of the effects against answers written by hand (`trips.expected.json`, frozen, and
//! `detours.expected.json` and `retakes.expected.json` in tests/fixtures/effects): the inventories are the ones the reader
//! wrote, no .NET needed.

use keel::effect_order::{Before, Orders};
use keel::effects::Inventory;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

const DIR: &str = "tests/fixtures/effects";

const PROGRAMS: [&str; 12] = [
    "accounts",
    "books",
    "buses",
    "constructs",
    "couriers",
    "detours",
    "layers",
    "parcels",
    "plots",
    "retakes",
    "stocks",
    "trips",
];

fn text(name: &str) -> String {
    std::fs::read_to_string(format!("{DIR}/{name}")).unwrap_or_else(|e| panic!("{name}: {e}"))
}

fn expected(program: &str) -> Value {
    serde_json::from_str(&text(&format!("{program}.expected.json"))).unwrap()
}

fn inventory(name: &str) -> Inventory {
    Inventory::parse(&text(name)).unwrap_or_else(|e| panic!("{name}: {e}"))
}

fn strings(v: &Value) -> Vec<String> {
    let all = v.as_array().map(Vec::as_slice).unwrap_or_default();
    all.iter()
        .map(|s| s.as_str().unwrap().to_string())
        .collect()
}

/// What the report says of one entry, in the words of the expected answers.
fn answers(inventory: &Inventory, entry: &str, names: &BTreeMap<String, String>) -> Value {
    let orders = Orders::new(inventory).unwrap();
    let id = format!("Desk.{entry}");
    let place = inventory
        .entries
        .iter()
        .find(|e| e.ends_with(&format!(".{id}")))
        .unwrap()
        .clone();
    let name = |path: &str| -> String {
        let hops = path.strip_prefix(&format!("{id} > ")).unwrap_or(path);
        let found = names.iter().find(|(_, hop)| *hop == hops);
        found.map_or_else(|| panic!("no name for {path}"), |(n, _)| n.clone())
    };
    let of_hop = |hop: &str| -> Vec<String> {
        let own = names
            .iter()
            .filter(|(_, h)| h.starts_with(&format!("{hop} >")) || *h == hop);
        own.map(|(n, _)| n.clone()).collect()
    };
    let order: BTreeSet<String> = orders
        .pairs(&id)
        .into_iter()
        .map(|p| {
            let (a, b) = (name(p.first), name(p.then));
            match p.order {
                Before::Always => format!("{a} always {b}"),
                Before::Maybe => format!("{a} maybe {b}"),
                Before::Unknown(why) => format!("{a} unknown {b}: {why}"),
            }
        })
        .collect();
    let method = orders.method(&place).unwrap();
    let mut conditions = BTreeMap::new();
    for w in &method.writes {
        for n in of_hop(&w.call) {
            let all: Vec<String> = w
                .conditions
                .iter()
                .map(|c| format!("{} | {}", c.test, c.is))
                .collect();
            if !all.is_empty() {
                conditions.insert(n, all);
            }
        }
    }
    let mut windows = BTreeMap::new();
    for w in &method.windows {
        for a in of_hop(&w.first) {
            for b in of_hop(&w.then) {
                let mut key = format!("{a} {} {b}", if w.always { "always" } else { "maybe" });
                if w.after_exception {
                    key += ", after an exception";
                }
                if w.next_turn {
                    key += ", next turn";
                }
                if w.transaction.is_some() {
                    key += ", in a transaction";
                }
                if w.retry.is_some() {
                    key += ", run again";
                }
                let stops: Vec<String> = w.stops.iter().map(|s| s.what.clone()).collect();
                assert!(
                    windows.insert(key.clone(), stops).is_none(),
                    "{key} told twice"
                );
            }
        }
    }
    json!({ "order": order, "conditions": conditions, "windows": windows })
}

fn check(
    name: &str,
    inventory: &Inventory,
    entry: &str,
    want: &Value,
    names: &BTreeMap<String, String>,
) -> Option<String> {
    let got = answers(inventory, entry, names);
    let order: BTreeSet<String> = strings(&want["order"]).into_iter().collect();
    let empty = json!({});
    let or_empty = |v: &Value| {
        if v.is_null() {
            empty.clone()
        } else {
            v.clone()
        }
    };
    let want = json!({
        "order": order,
        "conditions": or_empty(&want["conditions"]),
        "windows": or_empty(&want["windows"]),
    });
    (got != want).then(|| format!("{name}\n  want {want}\n  got  {got}"))
}

fn names(expected: &Value) -> BTreeMap<String, String> {
    serde_json::from_value(expected["writes"].clone()).unwrap()
}

fn every_entry(program: &str, count: usize) {
    let expected = expected(program);
    let (inventory, names) = (
        inventory(&format!("{program}.effects.json")),
        names(&expected),
    );
    let entries = expected["entries"].as_object().unwrap();
    assert_eq!(entries.len(), count);
    let wrong: Vec<String> = entries
        .iter()
        .filter_map(|(e, want)| check(e, &inventory, e, want, &names))
        .collect();
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn every_entry_gets_the_answer_written_by_hand() {
    every_entry("trips", 12);
}

#[test]
fn the_ways_that_are_less_straight_too() {
    every_entry("detours", 12);
}

#[test]
fn a_function_that_is_run_again_too() {
    every_entry("retakes", 9);
}

#[test]
fn a_shared_cache_keeps_what_a_lock_does_not() {
    every_entry("stocks", 4);
    // The cache of the program itself goes with it, and a write says that it is one of a cache.
    let (_, said, _) = keel(&[
        &format!("{DIR}/stocks.effects.json"),
        "--method",
        "Reserves",
    ]);
    let take = "  A  line 20   IDatabaseAsync.StringDecrementAsync#1\n       writes  StackExchange.Redis.IDatabaseAsync.StringDecrementAsync [cache] Desk.cs:20\n";
    assert!(said.contains(take), "{said}");
    assert!(
        !said.contains("Microsoft.Extensions.Caching.Memory"),
        "{said}"
    );
}

/// A method that the reader could not order may run its one write twice.
#[test]
fn a_method_without_ways_does_not_say_that_nothing_follows() {
    let mut v: Value = serde_json::from_str(&text("stocks.effects.json")).unwrap();
    let flows = v["flows"].as_array_mut().unwrap();
    let looks = flows.iter_mut().find(|f| f["of"] == "Stocks.Desk.Looks");
    let looks = looks.unwrap().as_object_mut().unwrap();
    looks.remove("points");
    looks.insert("unknown".into(), json!("a goto"));
    looks.insert(
        "unplaced".into(),
        json!([" > DbContext.SaveChangesAsync#1"]),
    );
    let inventory = Inventory::parse(&v.to_string()).unwrap();
    let r = Orders::new(&inventory).unwrap().report();
    let said = keel::effect_order::render(&r, None, false);
    assert!(
        !said.contains("No write follows another in Stocks.Desk.Looks"),
        "{said}"
    );
    assert!(
        said.contains("The order is not known here: a goto"),
        "{said}"
    );
}

/// Every call of a Redis database, in version 2.8 of its client, by what it leaves behind.
#[test]
fn a_redis_call_is_a_read_only_when_its_name_says_so() {
    let base: Value = serde_json::from_str(&text("stocks.effects.json")).unwrap();
    // The write of Looks comes after three calls to Redis: put each name in the place of the first.
    let first = "StackExchange.Redis.IDatabaseAsync.KeyExistsAsync";
    let writes = |name: &str| {
        let callee = format!("StackExchange.Redis.IDatabaseAsync.{name}");
        let json = base.to_string().replace(first, &callee);
        let orders = Inventory::parse(&json).unwrap();
        !Orders::new(&orders).unwrap().pairs("Desk.Looks").is_empty()
    };
    for name in [
        "StringSet",
        "StringSetAsync",
        "StringGetSet",
        "StringGetDelete",
        "StringSetAndGet",
        "StringGetSetExpiry",
        "StringIncrement",
        "StringDecrementAsync",
        "StringAppend",
        "KeyDeleteAsync",
        "KeyExpire",
        "KeyRename",
        "KeyPersist",
        "HashSet",
        "HashDelete",
        "HashIncrement",
        "ListLeftPush",
        "ListRightPop",
        "ListTrim",
        "SetAdd",
        "SetPop",
        "SetRemove",
        "SetCombineAndStore",
        "SortedSetAdd",
        "SortedSetPop",
        "SortedSetRangeAndStore",
        "GeoSearchAndStore",
        "SortAndStore",
        "StreamAdd",
        "StreamReadGroup",
        "StreamAcknowledge",
        "ScriptEvaluate",
        "LockTake",
        "LockRelease",
        "Execute",
        "Publish",
        "SomethingNew",
    ] {
        assert!(writes(name), "{name} writes");
    }
    for name in [
        "StringGet",
        "StringGetAsync",
        "StringGetRange",
        "StringLength",
        "KeyExists",
        "KeyTimeToLive",
        "KeyExpireTime",
        "HashGetAll",
        "HashExistsAsync",
        "ListRange",
        "SetMembers",
        "SetContains",
        "SetCombine",
        "SortedSetRangeByScore",
        "SortedSetScore",
        "GeoSearch",
        "Sort",
        "StreamRead",
        "ScriptEvaluateReadOnly",
        "CreateBatch",
        "LockQuery",
    ] {
        assert!(!writes(name), "{name} keeps nothing");
    }
}

/// Calls that nobody knows may write: the report does not say that no write follows another. It
/// says so at the top, with what matters most first.
#[test]
fn unknown_calls_leave_the_report_without_a_conclusion() {
    let file = format!("{DIR}/buses.effects.json");
    let (_, said, _) = keel(&[&file]);
    let line = said
        .lines()
        .position(|l| l.starts_with("Cannot conclude for Buses.Flow.Loses"))
        .unwrap();
    assert_eq!(
        said.lines().nth(line).unwrap(),
        "Cannot conclude for Buses.Flow.Loses: no write is known to follow another, but 4 calls on its paths are unknown and may write: MediatR.IMediator.Send, System.Net.Mail.SmtpClient.SendMailAsync, System.IO.Stream.Flush, System.Text.Json.JsonSerializer.DeserializeAsync."
    );
    assert!(
        line < said
            .lines()
            .position(|l| l.starts_with("  A  line"))
            .unwrap()
    );
    assert!(
        !said.contains("No write follows another in Buses.Flow.Loses"),
        "{said}"
    );
    let (_, all, _) = keel(&[&file, "--all"]);
    assert!(
        all.contains("Cannot conclude for Buses.Flow.Loses"),
        "{all}"
    );

    assert!(
        std::fs::read_to_string("docs/effects-format.md")
            .unwrap()
            .contains(said.lines().nth(line).unwrap())
    );

    // What is named like a read comes last, a function received from elsewhere before it.
    let named = |from: &str, to: &str| {
        let json = text("buses.effects.json").replace(from, to);
        let inventory = Inventory::parse(&json).unwrap();
        let r = Orders::new(&inventory).unwrap().report();
        let loses = r.starts.iter().find(|s| s.entry == "Buses.Flow.Loses");
        loses.unwrap().may_write.clone()
    };
    let flush = "System.IO.Stream.Flush";
    let last = |names: &[String]| names.last().unwrap().clone();
    for read in [
        "Users.Store.FindByIdAsync",
        "Users.Store.GetRoles",
        "Users.Store.IsIn",
    ] {
        assert_eq!(last(&named(flush, read)), read);
    }
    for write in ["Users.Store.IssueAsync", "Users.Store.Settle"] {
        assert_eq!(named(flush, write)[2], write);
    }
    assert_eq!(named(flush, "System.Func.Invoke")[1], "System.Func.Invoke");

    // A send whose handler is followed is known: each command has written its own file.
    assert!(
        !said.contains("Cannot conclude for Buses.Flow.Sends"),
        "{said}"
    );
    let (_, buys, _) = keel(&[&file, "--method", "Buys"]);
    let pay = "\
  B  line 21   CommandBus.SendAsync#2
       writes  System.IO.File.WriteAllText [file] Bus.cs:64
  C  line 22   File.WriteAllText#1
";
    assert!(buys.contains(pay), "{buys}");

    let (_, json, _) = keel(&[&file, "--json"]);
    let json: Value = serde_json::from_str(&json).unwrap();
    let starts = json["starts"].as_array().unwrap();
    let start = |e: &str| {
        starts
            .iter()
            .find(|s| s["entry"] == format!("Buses.Flow.{e}"))
            .unwrap()
    };
    assert_eq!(start("Loses")["unknown"], 4);
    assert_eq!(start("Loses")["may_write"][0], "MediatR.IMediator.Send");
    assert_eq!(start("Sends")["unknown"], 0);

    // Nothing unknown: the report still says that no write follows another.
    let (_, looks, _) = keel(&[&format!("{DIR}/stocks.effects.json")]);
    assert!(
        looks.contains("No write follows another in Stocks.Desk.Looks, nor in what it calls."),
        "{looks}"
    );

    // A call to another program through WCF is a write like another.
    let (_, orders, _) = keel(&[
        &format!("{DIR}/couriers.effects.json"),
        "--method",
        "Orders",
    ]);
    let create = "       writes  Couriers.IOrders.CreateAsync [http] Clients.cs:18\n";
    assert!(orders.contains(create), "{orders}");
    assert!(
        orders.contains("  A then B, always\n") && orders.contains("  B then C, always\n"),
        "{orders}"
    );
}

#[test]
fn each_change_of_the_code_changes_the_answer() {
    let expected = expected("trips");
    let names = names(&expected);
    let changes = expected["changes"].as_object().unwrap();
    assert_eq!(changes.len(), 5);
    let base = answers(&inventory("trips.effects.json"), "Books", &names);
    let mut wrong = Vec::new();
    for (change, want) in changes {
        let changed = inventory(&format!("trips.{change}.effects.json"));
        wrong.extend(check(change, &changed, "Books", want, &names));
        assert_ne!(
            answers(&changed, "Books", &names),
            base,
            "{change} changes nothing"
        );
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// The answers were written before the code: neither they nor the program changes.
#[test]
fn the_expected_answers_are_the_frozen_ones() {
    use keel::predictions::{hex, sha256};
    let hash = |name: &str| hex(&sha256(text(name).as_bytes()));
    let frozen = text("trips.expected.json.sha256");
    assert_eq!(
        frozen.split_whitespace().next().unwrap(),
        hash("trips.expected.json")
    );
    for (file, want) in expected("trips")["sha256"].as_object().unwrap() {
        let name = file.strip_prefix(&format!("{DIR}/")).unwrap();
        assert_eq!(hash(name), want.as_str().unwrap(), "{file}");
    }
}

fn keel(args: &[&str]) -> (i32, String, String) {
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_keel"))
        .args(["sketch", "order"])
        .args(args)
        .output()
        .unwrap();
    let text = |b: Vec<u8>| String::from_utf8(b).unwrap();
    (
        out.status.code().unwrap(),
        text(out.stdout),
        text(out.stderr),
    )
}

#[test]
fn the_command_tells_the_windows_and_the_pairs() {
    let file = format!("{DIR}/trips.effects.json");
    let (code, said, _) = keel(&[&file]);
    assert_eq!(code, 0);
    // The block that docs/effects-format.md shows.
    let books = "\
Trips.Desk.Books  (Desk.cs)
  if      seat.Length == 0: false (line 12)
  A  line 17   Store.HoldAsync#1
       writes  System.Data.Common.DbCommand.ExecuteNonQueryAsync [db.write] Writers.cs:13
  B  line 24   Bank.ChargeAsync#1
       writes  System.Net.Http.HttpClient.PostAsync [http] Writers.cs:28
       if      fare <= 0: false (line 18)
  C  line 25   Printer.Print#1
       writes  System.IO.File.WriteAllText [file] Writers.cs:33
       if      fare <= 0: false (line 18)
  A then B, always
       stops if fare <= 0: true
       stops if one throws: Rules.Check#1
  B then C, always
";
    assert!(said.contains(books), "{said}");
    assert!(
        std::fs::read_to_string("docs/effects-format.md")
            .unwrap()
            .replace("\r\n", "\n")
            .contains(books)
    );
    // The letters follow the lines of the code: the write of the catch comes before the finally's.
    assert!(
        said.contains("  C  line 59   Store.SellAsync#1\n"),
        "{said}"
    );
    assert!(
        !said.contains("always before"),
        "the pairs were not asked for"
    );

    let (_, said, _) = keel(&[&file, "--pairs"]);
    let pair = "Desk.Books > Store.HoldAsync#1 > DbCommand.ExecuteNonQueryAsync#1\n  always before\nDesk.Books > Bank.ChargeAsync#1";
    assert!(said.contains(pair), "{said}");

    let (_, said, _) = keel(&["--json", "--pairs", &file]);
    let said: Value = serde_json::from_str(&said).unwrap();
    assert_eq!(said["methods"][0]["method"], "Trips.Desk.Books");
    assert!(
        said["pairs"]
            .as_array()
            .unwrap()
            .iter()
            .any(|p| p["order"]["unknown"] == "given to Task.WhenAll")
    );

    for (args, why) in [
        (vec![], "takes an inventory"),
        (vec![file.as_str(), "--every"], "unknown option --every"),
        (
            vec![file.as_str(), "--method"],
            "takes the name of a method",
        ),
        (
            vec![file.as_str(), "--method", "--all"],
            "takes the name of a method",
        ),
        (
            vec![file.as_str(), "--json", "--all"],
            "--json always gives everything",
        ),
        (
            vec![file.as_str(), "--method", "No.Such"],
            "no method that writes has the name No.Such",
        ),
    ] {
        let (code, _, said) = keel(&args);
        assert_eq!(code, 1);
        assert!(said.lines().next().unwrap().contains(why), "{said}");
    }
}

/// The windows of a text: told one by one, counted in a block, counted on the line of a method.
fn counted(said: &str) -> (usize, usize, usize) {
    let number = |s: &str| {
        s.split_whitespace()
            .next()
            .unwrap()
            .parse::<usize>()
            .unwrap()
    };
    let (mut told, mut again, mut below) = (0, 0, 0);
    for line in said.lines() {
        let apart = [
            " only when the transaction opened line ",
            " with a cache filled after a miss: ",
        ];
        if apart.iter().any(|a| line.contains(a)) {
            again += number(line);
        } else if !line.starts_with("  ") {
            continue;
        } else if let Some((_, rest)) = line.split_once(" writes, ").or(line.split_once(" write, "))
        {
            below += number(rest);
        } else if line.contains(" then ") {
            told += 1;
        }
    }
    (told, again, below)
}

/// The windows of `--json` as the text names them: once for two calls, whatever the number of
/// classes that answer them. A write that fails after it has written adds its line to the same one.
fn by_call(json: &Value) -> usize {
    let mut all = BTreeSet::new();
    for m in json["methods"].as_array().unwrap() {
        let letter = |call: &Value| {
            let writes = m["writes"].as_array().unwrap();
            let w = writes.iter().find(|w| w["call"] == *call).unwrap();
            w["letter"].clone()
        };
        for w in m["windows"].as_array().unwrap() {
            let mut w = w.clone();
            w["first"] = letter(&w["first"]);
            w["then"] = letter(&w["then"]);
            let stops = w["stops"].as_array_mut().unwrap();
            stops.retain(|s| s["kind"] != "after_write");
            w.as_object_mut().unwrap().remove("always");
            all.insert(format!("{} {w}", m["method"]));
        }
    }
    all.len()
}

#[test]
fn the_short_report_tells_or_counts_every_window() {
    // By hand from the expected answers; the three of Swaps, which is not an entry, are below.
    // Those of trips have 32: two of them are for the second class that answers `Sends`.
    let by_hand = BTreeMap::from([
        ("retakes", (9, 3, 3)),
        ("trips", (30, 0, 0)),
        ("detours", (26, 0, 0)),
    ]);
    for program in PROGRAMS {
        let file = format!("{DIR}/{program}.effects.json");
        let (_, json, _) = keel(&[&file, "--json"]);
        let total = by_call(&serde_json::from_str(&json).unwrap());
        let (told, again, below) = counted(&keel(&[&file]).1);
        if let Some(want) = by_hand.get(program) {
            assert_eq!((told, again, below), *want, "{program}");
        }
        assert_eq!(told + again + below, total, "{program}");
        let (_, all, _) = keel(&[&file, "--all"]);
        assert_eq!(
            counted(&all),
            (total, 0, 0),
            "{program}: --all counts nothing apart"
        );
    }
}

#[test]
fn a_retry_of_a_transaction_is_one_line_that_does_not_say_it_is_safe() {
    let file = format!("{DIR}/retakes.effects.json");
    let (_, said, _) = keel(&[&file]);
    // The block that docs/effects-format.md shows.
    let moves = "\
Retakes.Desk.Moves  (Desk.cs)
  A  line 19   Store.HoldAsync#1
       writes  System.Data.Common.DbCommand.ExecuteNonQueryAsync [db.write] Desk.cs:112
  B  line 20   Store.SellAsync#1
       writes  System.Data.Common.DbCommand.ExecuteNonQueryAsync [db.write] Desk.cs:119
  A then B, always; if both writes use it, in the transaction opened line 18
  2 more windows only when the transaction opened line 18 is run again: A then A, B then A. What the first run committed is kept, and a write may commit on its own. --all tells them
";
    assert!(said.contains(moves), "{said}");
    let docs = std::fs::read_to_string("docs/effects-format.md").unwrap();
    assert!(docs.replace("\r\n", "\n").contains(moves));
    for line in [
        "Told here: 9 windows. Only counted: 6. --all tells everything.",
        "No write follows another in Retakes.Desk.Passes itself. It leads to Retakes.Desk.Moves.",
        "No write follows another in Retakes.Desk.Once, nor in what it calls.",
        "No write follows another in Retakes.Desk.Either itself. It leads to Retakes.Desk.Charges, Retakes.Desk.Moves.",
        "  Desk.Swaps  Desk.cs:80  2 writes, 3 windows (2 only when a transaction is run again)",
    ] {
        assert!(said.lines().any(|l| l == line), "{line}\n{said}");
    }
    // Without a transaction to undo the first run, nothing is put aside: a request sent twice,
    // a write after the commit, a retry inside the transaction, a turn of a loop.
    let shown = |method: &str, windows: &[&str]| {
        let (code, said, _) = keel(&[&file, "--method", method]);
        assert_eq!(code, 0);
        let told: Vec<&str> = said.lines().filter(|l| l.contains(" then ")).collect();
        assert_eq!(told, windows, "{method}");
    };
    shown(
        "Desk.Posts",
        &[
            "  A then A, maybe, from one turn to the next",
            "  A then B, maybe",
        ],
    );
    shown(
        "Retakes.Desk.Keeps",
        &[
            "  A then A, maybe, from one turn to the next; if both writes use it, in the transaction opened line 50",
        ],
    );
    shown("Each", &["  A then A, maybe, from one turn to the next"]);

    // One method, asked for by the end of its name; with --all, every window of it.
    let (_, said, _) = keel(&[&file, "--method", "Desk.Swaps"]);
    assert_eq!(counted(&said), (1, 2, 0), "{said}");
    assert_eq!(said.matches("(Desk.cs)").count(), 1);
    let (_, said, _) = keel(&[&file, "--method", "Desk.Swaps", "--all"]);
    assert_eq!(counted(&said), (3, 0, 0), "{said}");
    // One that has nothing to tell is still found.
    let (_, said, _) = keel(&[&file, "--method", "Once"]);
    assert!(said.contains("  No write follows another here\n"), "{said}");
}

/// The line of a method called: short, with what its name needs to be found again.
#[test]
fn a_method_is_found_by_the_name_that_its_line_shows() {
    for program in ["books", "constructs", "layers", "parcels", "retakes"] {
        let file = format!("{DIR}/{program}.effects.json");
        let (_, said, _) = keel(&[&file]);
        let (_, below) = said.split_once("\nBelow them").expect(program);
        let lines = below.lines().skip(1).take_while(|l| !l.is_empty());
        for line in lines {
            let name = line.trim_start().split("  ").next().unwrap();
            let (code, told, _) = keel(&[&file, "--method", name]);
            assert_eq!(code, 0, "{program}: {name}");
            assert_eq!(
                told.matches("\n  A  line ").count(),
                1,
                "{program}: {name}\n{told}"
            );
        }
    }
    let line = |program: &str, line: &str| {
        let (_, said, _) = keel(&[&format!("{DIR}/{program}.effects.json")]);
        assert!(said.lines().any(|l| l == line), "{line}\n{said}");
    };
    // The dots of the parameters are not those of the name.
    line(
        "parcels",
        "  Ledger.HearAsync(Parcels.Arrived)  Dispatch.cs:23  2 writes, 1 window",
    );
    line("constructs", "  Flow.Again  Flow.cs:40  1 write, 1 window");
    let parcels = format!("{DIR}/parcels.effects.json");
    assert_eq!(keel(&[&parcels, "--method", "HearAsync"]).0, 0);
}

/// Several writes that never follow one another are not a method with something to tell.
#[test]
fn alternatives_are_not_told() {
    let mut v: Value = serde_json::from_str(&text("detours.effects.json")).unwrap();
    let picks = v["flows"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|f| f["of"] == "Detours.Desk.Picks")
        .unwrap();
    // `Picks` without its last call: one write or the other.
    picks["leads"].as_object_mut().unwrap().remove(" > Ink.C#1");
    for p in picks["points"].as_array_mut().unwrap() {
        if p["calls"] == json!([" > Ink.C#1"]) {
            p.as_object_mut().unwrap().remove("calls");
        }
    }
    let inventory = Inventory::parse(&v.to_string()).unwrap();
    let report = Orders::new(&inventory).unwrap().report();
    assert!(
        report
            .methods
            .iter()
            .all(|m| m.method != "Detours.Desk.Picks")
    );
    assert!(report.quiet.contains(&"Detours.Desk.Picks".to_string()));
}

// ---------------------------------------------------------------- a report that stays short

/// The block of one method in a text, without its first line.
fn block(said: &str, method: &str) -> String {
    let said = format!("\n{said}");
    let (_, rest) = said
        .split_once(&format!("\n{method}  ("))
        .unwrap_or_else(|| panic!("{method} is not told in\n{said}"));
    let (_, rest) = rest.split_once('\n').unwrap();
    let end = rest.find("\n\n").map_or(rest.len(), |i| i + 1);
    rest[..end].to_string()
}

fn plots(args: &[&str]) -> String {
    let file = format!("{DIR}/plots.effects.json");
    let (code, said, wrong) = keel(&[&[file.as_str()], args].concat());
    assert_eq!(code, 0, "{wrong}");
    said
}

const SAVE: &str = "Microsoft.EntityFrameworkCore.DbContext.SaveChangesAsync [db.write]";
const NOTE: &str = "       writes  System.IO.File.AppendAllTextAsync [file] Units.cs:28\n";
const CLOSE: &str = "       writes  System.IO.File.WriteAllTextAsync [file] Units.cs:30\n";

/// A condition that several writes have is told once, then by its number.
#[test]
fn a_condition_already_told_is_told_by_its_number() {
    let lends = format!(
        "  A  line 10   Journal.NoteAsync#1
{NOTE}  B  line 26   DbContext.SaveChangesAsync#1
       if 1    plot.Closed: false (line 11)
       if 2    plot.Held: false (line 16)
       if 3    plot.Size > 9: false (line 21)
  C  line 29   unit.SaveAsync(stop)
       one of  Seeds.SaveAsync#1, Tools.SaveAsync#1, Water.SaveAsync#1
       writes  {SAVE} in 3 places, first Units.cs:41
       if      1 to 3 above
       if      dry: true (line 27)
  D  line 37   Journal.CloseAsync#1
{CLOSE}       if      1 to 3 above
       if      plot.Name.Length == 0: false (line 32)
  A then B, always
       stops if plot.Closed: true
       stops if plot.Held: true
       stops if plot.Size > 9: true
  B then C, always
       stops if dry: false
  B then D, always
       stops if plot.Name.Length == 0: true
  C then D, maybe
       stops if Water.SaveAsync#1 fails after it has written
       stops if plot.Name.Length == 0: true
"
    );
    assert_eq!(block(&plots(&[]), "Plots.Desk.Lends"), lends);
}

/// A test with two sides that go on is no condition, though a call of one side may fail; and what
/// a catch writes depends on the tests before every call that may lead there.
#[test]
fn a_call_that_may_fail_makes_no_condition_of_the_tests_before_it() {
    let caught = "catch (Exception): caught (line 99)";
    depends(
        "Plots.Tries.Buys",
        &[
            ("A", &[]),
            ("B", &["plot.Held: true (line 92)"]),
            ("C", &[]),
            ("D", &[caught]),
            ("E", &[]),
        ],
    );
    let held = "plot.Held: false (line 114)";
    let caught = "catch (Exception): caught (line 121)";
    depends(
        "Plots.Tries.Sells",
        &[("A", &[]), ("B", &[held]), ("C", &[held, caught])],
    );
}

type Conditions = BTreeMap<String, BTreeSet<String>>;

/// What the text says that each write of a method depends on, following the numbers.
fn conditions_told(block: &str) -> Conditions {
    let mut all: Conditions = BTreeMap::new();
    let mut shared: BTreeSet<String> = BTreeSet::new();
    let mut numbered: BTreeMap<usize, String> = BTreeMap::new();
    let mut at = String::new();
    for line in block.lines() {
        if let Some(c) = line.strip_prefix("  if      ") {
            shared.insert(c.to_string());
        } else if let Some((letter, _)) = line.trim_start().split_once("  line ") {
            at = letter.to_string();
            all.insert(at.clone(), shared.clone());
        } else if let Some(said) = line.strip_prefix("       if ") {
            let own = all.get_mut(&at).unwrap();
            let (number, c) = (said[..5].trim(), &said[5..]);
            if let Some(list) = c.strip_suffix(" above") {
                for part in list.split(", ") {
                    let (from, to) = part.split_once(" to ").unwrap_or((part, part));
                    for n in from.parse::<usize>().unwrap()..=to.parse().unwrap() {
                        own.insert(numbered[&n].clone());
                    }
                }
            } else {
                own.insert(c.to_string());
                if !number.is_empty() {
                    numbered.insert(number.parse().unwrap(), c.to_string());
                }
            }
        }
    }
    all
}

/// Whatever the program, the text alone gives back the conditions of each write, no more and no
/// less. Which class answers a call is said by the names under its letter.
#[test]
fn the_text_gives_back_every_condition_of_every_write() {
    for program in PROGRAMS {
        let file = format!("{DIR}/{program}.effects.json");
        let (_, json, _) = keel(&[&file, "--json"]);
        let json: Value = serde_json::from_str(&json).unwrap();
        let (_, all, _) = keel(&[&file, "--all"]);
        for m in json["methods"].as_array().unwrap() {
            let method = m["method"].as_str().unwrap();
            let writes = m["writes"].as_array().unwrap();
            let mut want: Conditions = BTreeMap::new();
            for w in writes {
                let letter = w["letter"].as_str().unwrap();
                let alone = writes.iter().filter(|o| o["letter"] == letter).count() == 1;
                let own = want.entry(letter.into()).or_default();
                let conditions = w["conditions"].as_array().unwrap();
                for (i, c) in conditions.iter().enumerate() {
                    assert!(!conditions[..i].contains(c), "{method}: {c} told twice");
                    if alone || c["test"] != w["quote"] {
                        let text = |k: &str| c[k].as_str().unwrap();
                        assert!(text("test").len() <= 100, "the text cuts it");
                        own.insert(format!(
                            "{}: {} (line {})",
                            text("test"),
                            text("is"),
                            c["line"]
                        ));
                    }
                }
            }
            assert_eq!(conditions_told(&block(&all, method)), want, "{method}");
        }
    }
}

/// What each write of a method depends on, whatever the numbers in the text.
fn depends(method: &str, want: &[(&str, &[&str])]) {
    let told = conditions_told(&block(&plots(&[]), method));
    let own = |all: &[&str]| all.iter().map(|c| c.to_string()).collect();
    let want: Conditions = want.iter().map(|w| (w.0.into(), own(w.1))).collect();
    assert_eq!(told, want, "{method}");
}

/// A test before a query does not decide what comes after both of its sides.
#[test]
fn a_function_given_to_a_query_makes_no_condition() {
    depends(
        "Plots.Tries.Starts",
        &[("A", &["plot is null: true (line 130)"]), ("B", &[])],
    );
}

/// What a function that may be run again throws leaves the method, or leads to a catch around it.
/// It never leads to a catch that comes later, which only the next run could reach.
#[test]
fn an_exception_does_not_lead_to_a_catch_after_what_is_run_again() {
    let both = [
        "await garden.Plots.FirstOrDefaultAsync(p => p.Id == id, stop) ??: not null (line 15)",
        "plot.Closed: false (line 16)",
    ];
    depends("Plots.Tries.Lends", &[("A", &both), ("B", &both)]);
    let caught = [
        "plot.Closed: true (line 43)",
        "catch (Exception e): caught (line 52)",
    ];
    depends(
        "Plots.Tries.Keeps",
        &[
            ("A", &["plot.Closed: false (line 43)"]),
            ("B", &caught),
            ("C", &[]),
        ],
    );
}

/// One call that several classes answer is one letter, and one window with each other call.
#[test]
fn a_call_is_one_write_whatever_the_number_of_its_classes() {
    let said = plots(&[]);
    let keeps = format!(
        "  A  line 44   unit.SaveAsync(stop)
       one of  Seeds.SaveAsync#1, Tools.SaveAsync#1, Water.SaveAsync#1
       writes  {SAVE} in 3 places, first Units.cs:41
  B  line 45   Journal.NoteAsync#1
{NOTE}  A then B, always
       stops if Water.SaveAsync#1 fails after it has written
"
    );
    assert_eq!(block(&said, "Plots.Desk.Keeps"), keeps);
    // `always` needs every class to write.
    let rings = format!(
        "  A  line 51   bell.RingAsync(name, stop)
       one of  Paper.RingAsync#1, Radio.RingAsync#1 (1 more has no known write)
       writes  System.IO.File.AppendAllTextAsync [file] Units.cs:67
       writes  System.Net.Http.HttpClient.PostAsync [http] Units.cs:72
  B  line 52   Journal.NoteAsync#1
{NOTE}  A then B, maybe
"
    );
    assert_eq!(block(&said, "Plots.Desk.Rings"), rings);
    // Two calls on one line are two writes.
    let save = |letter: &str, n: usize| {
        format!(
            "  {letter}  line 58   unit.SaveAsync(stop)
       one of  Seeds.SaveAsync#{n}, Tools.SaveAsync#{n}, Water.SaveAsync#{n}
       writes  {SAVE} in 3 places, first Units.cs:41
"
        )
    };
    let repeats = format!(
        "{}{}  A then B, always\n       stops if Water.SaveAsync#1 fails after it has written\n",
        save("A", 1),
        save("B", 2)
    );
    assert_eq!(block(&said, "Plots.Desk.Repeats"), repeats);
    // Its classes follow each other from one turn to the next only.
    let turns = block(&said, "Plots.Desk.Turns");
    let windows: Vec<&str> = turns.lines().filter(|l| l.contains(" then ")).collect();
    assert_eq!(windows, ["  A then A, maybe, from one turn to the next"]);

    // --all tells each class with what it writes, and --json has a window for each.
    let all = block(&plots(&["--all"]), "Plots.Desk.Rings");
    let each = "  A  line 51   bell.RingAsync(name, stop)
       one of  Paper.RingAsync#1
       writes  System.IO.File.AppendAllTextAsync [file] Units.cs:67
       one of  Radio.RingAsync#1
       writes  System.Net.Http.HttpClient.PostAsync [http] Units.cs:72
       1 more has no known write
";
    assert!(all.starts_with(each), "{all}");
    let json: Value = serde_json::from_str(&plots(&["--json"])).unwrap();
    let methods = json["methods"].as_array().unwrap();
    let repeats = methods.iter().find(|m| m["method"] == "Plots.Desk.Repeats");
    assert_eq!(repeats.unwrap()["windows"].as_array().unwrap().len(), 9);

    // A call that goes to another program or to a class of the code is one too.
    let couriers = format!("{DIR}/couriers.effects.json");
    let (_, keep, _) = keel(&[&couriers, "--method", "Depot.KeepAsync"]);
    assert!(
        keep.contains("       one of  IStock.PutAsync#1, StoredStock.PutAsync#1\n"),
        "{keep}"
    );
    assert!(!keep.contains("order unknown"), "{keep}");
}

/// Keeping in a cache what the database says, because the cache held nothing: these windows are
/// counted with their reason. The writes on each side still follow each other.
#[test]
fn a_cache_filled_after_a_miss_is_counted_apart() {
    let said = plots(&[]);
    let moves = format!(
        "  A  line 26   Journal.NoteAsync#1
{NOTE}  B  line 27   Cached.IdOf#1
       writes  StackExchange.Redis.IDatabaseAsync.StringSetAsync [cache] Units.cs:97, after a miss
       writes  Microsoft.Extensions.Caching.Distributed.DistributedCacheExtensions.SetStringAsync [cache] Units.cs:109, after a miss
  C  line 28   Journal.CloseAsync#1
{CLOSE}  A then C, always
       stops if one throws: Cached.IdOf#1 (or is cancelled)
  2 more windows with a cache filled after a miss: A then B, B then C. It keeps what a query read, which may be out of date later. --all tells them
"
    );
    assert_eq!(block(&said, "Plots.Cached.Moves"), moves);
    let docs = std::fs::read_to_string("docs/effects-format.md").unwrap();
    assert!(docs.replace("\r\n", "\n").contains(&moves));
    let reads = block(&said, "Plots.Cached.Reads");
    let last = "  1 more window with a cache filled after a miss: A then B. ";
    assert!(
        reads.contains(last) && !reads.contains("maybe") && !reads.contains("always"),
        "{reads}"
    );
    let all = plots(&["--all"]);
    for window in [
        "  A then B, always\n",
        "  B then C, maybe\n",
        "  A then C, always\n",
    ] {
        assert!(
            block(&all, "Plots.Cached.Moves").contains(window),
            "{window}"
        );
    }
    let json: Value = serde_json::from_str(&plots(&["--json"])).unwrap();
    let methods = json["methods"].as_array().unwrap();
    let filled: Vec<&str> = methods
        .iter()
        .filter(|m| {
            m["writes"]
                .as_array()
                .unwrap()
                .iter()
                .any(|w| w["fill"] == true)
        })
        .map(|m| m["method"].as_str().unwrap())
        .collect();
    assert_eq!(
        filled,
        ["Moves", "Reads", "Rests", "Labels", "Buys"].map(|m| format!("Plots.Cached.{m}"))
    );
    // In a transaction, the cache may keep what is never saved: this window is told.
    let buys = block(&said, "Plots.Cached.Buys");
    let told = "  A then B, always; if both writes use it, in the transaction opened line ";
    assert!(
        buys.contains(told) && !buys.contains("more window"),
        "{buys}"
    );

    // In doubt, a write like another: changed and written back, a mark, what the caller asked for,
    // a cache that held something, another key, an object that may be changed and not saved.
    for method in [
        "Takes", "Marks", "Starts", "Holds", "Forces", "Mixes", "Slips", "Grows", "Finds", "Picks",
    ] {
        let told = block(&said, &format!("Plots.Cached.{method}"));
        let order = if method == "Marks" { "always" } else { "maybe" };
        assert!(told.contains(&format!("\n  A then B, {order}\n")), "{told}");
        assert!(!told.contains("a miss"), "{told}");
    }
}

/// The names that open the report are those worth a look; what is left out is counted at the end.
#[test]
fn the_first_names_are_worth_a_look() {
    let said = plots(&[]);
    let cannot: Vec<&str> = said
        .lines()
        .filter(|l| l.starts_with("Cannot conclude"))
        .collect();
    let strategy = "Microsoft.EntityFrameworkCore.ExecutionStrategyExtensions.ExecuteAsync";
    assert_eq!(
        cannot,
        [
            "Cannot conclude for Plots.Calls.Opens: no write is known to follow another, but 2 calls on its paths are unknown and may write: Plots.Calls.Opened, Plots.Sign.Changed.".to_string(),
            format!("Cannot conclude for Plots.Calls.Hands: no write is known to follow another, but 4 calls on its paths are unknown and may write: {strategy}, System.Func.Invoke, System.Reflection.MethodBase.Invoke."),
        ]
    );
    // The compiler removes a call to a partial method that has no body: it is nowhere.
    assert!(!text("plots.effects.json").contains("Client.Configure"));
    for line in [
        "3 methods called only log or print, and are not counted as unknown: Microsoft.Extensions.Logging.LoggerExtensions.LogError, Microsoft.Extensions.Logging.LoggerExtensions.LogInformation, System.Console.WriteLine".to_string(),
        format!("2 methods called run a function that is told where it is written, on some paths: {strategy}, System.Func.Invoke"),
    ] {
        assert!(said.lines().any(|l| l == line), "{line}\n{said}");
    }
}

#[test]
fn an_inventory_without_the_ways_is_still_read_but_says_no_order() {
    let mut old: Value = serde_json::from_str(&text("trips.effects.json")).unwrap();
    old.as_object_mut().unwrap().remove("flows");
    let old = Inventory::parse(&old.to_string()).unwrap();
    let why = Orders::new(&old).err().expect("no order without the ways");
    assert!(why.contains("flows"), "{why}");
}

#[test]
fn ways_that_lead_nowhere_are_refused() {
    let whole: Value = serde_json::from_str(&text("trips.effects.json")).unwrap();
    let flows = whole["flows"].as_array().unwrap();
    let books = flows
        .iter()
        .position(|f| f["of"] == "Trips.Desk.Books")
        .unwrap();
    // One value of a flow changed.
    let refused = |field: &str, value: Value, why: &str| {
        let mut v = whole.clone();
        *v["flows"][books].pointer_mut(field).unwrap() = value;
        let said = Inventory::parse(&v.to_string()).unwrap_err().to_string();
        assert!(said.contains(why), "{said}");
    };
    let nowhere = json!({ " > A.B#1": "No.Such" });
    let other = flows[books - 1]["of"].clone();
    refused(
        "/points/3/next",
        json!([999]),
        "points[3]: leads to no point",
    );
    refused("/leads", nowhere, "no flow is of 'No.Such'");
    refused("/points", json!([]), "points, or why they are unknown");
    refused("/points", json!([{}, {}]), "the two ends are missing");
    refused(
        "/points/3",
        json!({ "is": ["a"], "next": [1] }),
        "one for each way of the test",
    );
    refused("/of", other, "given twice");
}
