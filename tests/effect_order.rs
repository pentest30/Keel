//! The order of the effects against answers written by hand (`trips.expected.json`, frozen, and
//! `detours.expected.json` in tests/fixtures/effects): the inventories are the ones the reader
//! wrote, no .NET needed.

use keel::effect_order::{Before, Orders};
use keel::effects::Inventory;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

const DIR: &str = "tests/fixtures/effects";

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
                let stops: Vec<String> = w.stops.iter().map(|s| s.what.clone()).collect();
                assert!(
                    windows.insert(key.clone(), stops).is_none(),
                    "{key} told twice"
                );
            }
        }
    }
    serde_json::json!({ "order": order, "conditions": conditions, "windows": windows })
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
    let empty = serde_json::json!({});
    let or_empty = |v: &Value| {
        if v.is_null() {
            empty.clone()
        } else {
            v.clone()
        }
    };
    let want = serde_json::json!({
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
        (vec![file.as_str(), "--all"], "unknown option --all"),
    ] {
        let (code, _, said) = keel(&args);
        assert_eq!(code, 1);
        assert!(said.lines().next().unwrap().contains(why), "{said}");
    }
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
        if p["calls"] == serde_json::json!([" > Ink.C#1"]) {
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
    let refused = |change: &dyn Fn(&mut Value)| {
        let mut v = whole.clone();
        change(&mut v["flows"][0]);
        Inventory::parse(&v.to_string())
            .err()
            .expect("it is refused")
            .to_string()
    };
    let cases: [(&dyn Fn(&mut Value), &str); 6] = [
        (
            &|f| f["points"][3]["next"] = serde_json::json!([999]),
            "points[3]: leads to no point",
        ),
        (
            &|f| f["leads"] = serde_json::json!({ " > A.B#1": "No.Such" }),
            "no flow is of 'No.Such'",
        ),
        (
            &|f| f["points"] = serde_json::json!([]),
            "points, or why they are unknown",
        ),
        (
            &|f| f["points"] = serde_json::json!([{}, {}]),
            "the start and the two ends are missing",
        ),
        (
            &|f| f["points"][3]["is"] = serde_json::json!(["a", "b", "c"]),
            "one for each way of the test",
        ),
        (
            &|f| f["of"] = whole["flows"][1]["of"].clone(),
            "given twice",
        ),
    ];
    for (change, why) in cases {
        let said = refused(change);
        assert!(said.contains(why), "{said}");
    }
}
