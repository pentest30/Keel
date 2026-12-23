//! Predictions frozen before a calculation, and the comparison with its results.
//!
//! The protocol: write the predictions, freeze them (`keel predictions freeze <file>`
//! records the file's SHA-256 and the time beside it), then run the sketch with
//! `--predictions <file>`. The run refuses predictions that were not frozen, or that
//! changed since, and prints each prediction against the computed verdict.
//!
//! Predictions on a sketch file are frozen with it (`--sketch <file>`): the record also
//! holds the sketch file's SHA-256, and the run refuses a sketch file that changed since.
//!
//! A prediction names a design, a fault set and a property, the verdict expected
//! (`holds`, `fails`, or `conditional` when a hypothesis no source settles is explored
//! both ways and the verdict rests on it) and a confidence in percent. Who asked which question and who
//! found which answer stays a human record: this module only compares.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fmt::Write as _;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Predictions {
    /// The sketch they are for, such as `presence`.
    pub sketch: String,
    /// Model size, when the sketch has one (connections for `presence`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub connections: Option<usize>,
    /// The sizes of a sketch file, by the names of its parameters.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub params: BTreeMap<String, usize>,
    /// Hypotheses the predictions are made under: true assumed, false withdrawn. Those
    /// not listed follow the sources.
    #[serde(default)]
    pub hypotheses: BTreeMap<String, bool>,
    pub predictions: Vec<Prediction>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Prediction {
    pub design: String,
    /// `none`, or fault names joined by `+` (`lapse+crash`).
    pub faults: String,
    pub property: String,
    pub verdict: Expected,
    /// In percent, 50 to 100.
    pub confidence: u8,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub why: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Expected {
    Holds,
    Fails,
    /// Holds one way and fails the other, over a hypothesis explored both ways.
    Conditional,
}

/// What a calculation gave for one prediction.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Computed {
    Holds,
    Fails,
    Conditional,
    /// The state budget ran out first.
    Inconclusive,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    Hit,
    Miss,
    /// No verdict to compare with.
    Open,
}

#[derive(Clone, Debug, Serialize)]
pub struct Row {
    pub prediction: Prediction,
    pub computed: Computed,
    pub outcome: Outcome,
    /// States explored for it.
    pub states: usize,
}

#[derive(Clone, Debug, Serialize)]
pub struct Comparison {
    pub file: String,
    pub sha256: String,
    pub frozen_at: String,
    /// The Keel that computed the verdicts: version and commit.
    pub keel: String,
    /// The sketch file the verdicts come from; `None` for a native sketch.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sketch: Option<SketchFile>,
    pub rows: Vec<Row>,
}

/// The sketch file of a comparison.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct SketchFile {
    pub file: String,
    pub sha256: String,
    /// The predictions were frozen with this very file.
    pub frozen: bool,
    /// The size of every parameter.
    pub sizes: BTreeMap<String, usize>,
}

/// Predictions read back, and what their freezing recorded.
#[derive(Clone, Debug)]
pub struct Frozen {
    pub predictions: Predictions,
    pub sha256: String,
    pub at: String,
    /// The SHA-256 of the sketch file they were frozen with, if any.
    pub sketch: Option<String>,
}

/// This build of Keel: its version and the commit it was built from, `+modified` when
/// the working tree differed from it (`unknown` outside a git checkout).
pub fn keel_version() -> String {
    format!(
        "{} ({})",
        env!("CARGO_PKG_VERSION"),
        option_env!("KEEL_COMMIT").unwrap_or("unknown")
    )
}

impl Predictions {
    pub fn parse(text: &str) -> Result<Predictions, String> {
        let p: Predictions = serde_json::from_str(text).map_err(|e| e.to_string())?;
        let mut errors = Vec::new();
        for (i, x) in p.predictions.iter().enumerate() {
            if !(50..=100).contains(&x.confidence) {
                errors.push(format!(
                    "predictions[{i}].confidence: {} is not between 50 and 100",
                    x.confidence
                ));
            }
        }
        if errors.is_empty() {
            Ok(p)
        } else {
            Err(errors.join("; "))
        }
    }
}

/// The record written beside a frozen file: `<file>.sha256`.
pub fn freeze_path(file: &str) -> String {
    format!("{file}.sha256")
}

/// Freezes a predictions file: checks that it parses, and writes its SHA-256 and the
/// time (UTC) beside it, then the SHA-256 and the path of the sketch file they are for, if
/// any. Refuses to freeze again a file already frozen.
pub fn freeze(file: &str, sketch: Option<(&str, &str)>) -> Result<String, String> {
    let bytes = std::fs::read(file).map_err(|e| format!("{file}: {e}"))?;
    let text = String::from_utf8(bytes.clone()).map_err(|_| format!("{file}: not UTF-8"))?;
    Predictions::parse(&text).map_err(|e| format!("{file}: {e}"))?;
    let record = freeze_path(file);
    if std::path::Path::new(&record).exists() {
        return Err(format!(
            "{record} exists: these predictions are already frozen (write a new file to predict again)"
        ));
    }
    let hash = hex(&sha256(&bytes));
    let at = utc_now();
    let mut text = format!("{hash}  {file}\nfrozen {at}");
    if let Some((sha256, path)) = sketch {
        let _ = write!(text, "\nsketch {sha256}  {path}");
    }
    std::fs::write(&record, format!("{text}\n")).map_err(|e| format!("{record}: {e}"))?;
    Ok(text)
}

/// Reads frozen predictions: the file must match the hash recorded when it was frozen.
pub fn read_frozen(file: &str) -> Result<Frozen, String> {
    let bytes = std::fs::read(file).map_err(|e| format!("{file}: {e}"))?;
    let record = freeze_path(file);
    let rec = std::fs::read_to_string(&record).map_err(|_| {
        format!("{file} is not frozen: run `keel predictions freeze {file}` before the calculation")
    })?;
    let mut lines = rec.lines();
    let frozen_hash = lines
        .next()
        .and_then(|l| l.split_whitespace().next())
        .ok_or_else(|| format!("{record}: no hash"))?
        .to_string();
    let at = lines
        .next()
        .and_then(|l| l.strip_prefix("frozen "))
        .ok_or_else(|| format!("{record}: no freezing time"))?
        .to_string();
    let sketch = match lines.find(|l| !l.trim().is_empty()) {
        None => None,
        Some(l) => {
            let hash = l.strip_prefix("sketch ").and_then(|l| l.split(' ').next());
            let is_hash = |h: &&str| h.len() == 64 && h.bytes().all(|b| b.is_ascii_hexdigit());
            let hash = hash.filter(is_hash);
            Some(hash.ok_or_else(|| format!("{record}: no SHA-256 of a sketch file in '{l}'"))?)
        }
    }
    .map(str::to_string);
    let hash = hex(&sha256(&bytes));
    if hash != frozen_hash {
        return Err(format!(
            "{file} changed after it was frozen at {at} (SHA-256 {hash}, frozen {frozen_hash})"
        ));
    }
    let text = String::from_utf8(bytes).map_err(|_| format!("{file}: not UTF-8"))?;
    let predictions = Predictions::parse(&text).map_err(|e| format!("{file}: {e}"))?;
    Ok(Frozen {
        predictions,
        sha256: hash,
        at,
        sketch,
    })
}

pub fn outcome(expected: Expected, computed: Computed) -> Outcome {
    match (expected, computed) {
        (_, Computed::Inconclusive) => Outcome::Open,
        (Expected::Holds, Computed::Holds)
        | (Expected::Fails, Computed::Fails)
        | (Expected::Conditional, Computed::Conditional) => Outcome::Hit,
        _ => Outcome::Miss,
    }
}

/// How the text names a design. Its code is empty when a sketch file has nothing to choose
/// and no flag is on, which is the design as built.
pub(crate) fn design_name(code: &str) -> &str {
    if code.is_empty() { "(as built)" } else { code }
}

/// The comparison as text: one line per prediction, then the counts, overall and by
/// confidence.
pub fn render(c: &Comparison) -> String {
    let mut out = format!(
        "Predictions {} (SHA-256 {}), frozen {}; computed by Keel {}\n",
        c.file, c.sha256, c.frozen_at, c.keel
    );
    if let Some(s) = &c.sketch {
        let _ = write!(out, "Sketch {} (SHA-256 {})", s.file, s.sha256);
        out.push_str(if s.frozen {
            ", the one the predictions were frozen with.\n"
        } else {
            ". The predictions were frozen without the SHA-256 of a sketch file: nothing shows whether this one changed since.\n"
        });
        if !s.sizes.is_empty() {
            let all: Vec<String> = s.sizes.iter().map(|(k, n)| format!("{k} {n}")).collect();
            let _ = writeln!(out, "Sizes: {}.", all.join(", "));
        }
    }
    out.push('\n');
    let _ = writeln!(
        out,
        "{:<30}{:<14}{:<10}{:<16}{:<14}result",
        "design", "faults", "property", "predicted", "computed"
    );
    for r in &c.rows {
        let p = &r.prediction;
        let predicted = format!(
            "{} {}%",
            match p.verdict {
                Expected::Holds => "holds",
                Expected::Fails => "FAILS",
                Expected::Conditional => "CONDITIONAL",
            },
            p.confidence
        );
        let computed = match r.computed {
            Computed::Holds => "holds",
            Computed::Fails => "FAILS",
            Computed::Conditional => "CONDITIONAL",
            Computed::Inconclusive => "inconclusive",
        };
        let result = match r.outcome {
            Outcome::Hit => "hit",
            Outcome::Miss => "MISS",
            Outcome::Open => "no verdict",
        };
        let _ = writeln!(
            out,
            "{:<30}{:<14}{:<10}{:<16}{:<14}{result}",
            design_name(&p.design),
            p.faults,
            p.property,
            predicted,
            computed
        );
    }
    let count = |f: &dyn Fn(&Row) -> bool| c.rows.iter().filter(|r| f(r)).count();
    let hits = count(&|r| r.outcome == Outcome::Hit);
    let misses = count(&|r| r.outcome == Outcome::Miss);
    let open = count(&|r| r.outcome == Outcome::Open);
    let _ = writeln!(
        out,
        "\nHits: {hits}; misses: {misses}; without a verdict: {open}; of {} predictions.",
        c.rows.len()
    );
    for (lo, hi) in [(50u8, 69u8), (70, 84), (85, 100)] {
        let band: Vec<&Row> = c
            .rows
            .iter()
            .filter(|r| (lo..=hi).contains(&r.prediction.confidence) && r.outcome != Outcome::Open)
            .collect();
        if band.is_empty() {
            continue;
        }
        let h = band.iter().filter(|r| r.outcome == Outcome::Hit).count();
        let _ = writeln!(
            out,
            "  confidence {lo}-{hi}%: {h} of {} right ({}%)",
            band.len(),
            h * 100 / band.len()
        );
    }
    let missed: Vec<&Row> = c
        .rows
        .iter()
        .filter(|r| r.outcome == Outcome::Miss)
        .collect();
    if !missed.is_empty() {
        out.push_str("\nMisses:\n");
        for r in missed {
            let p = &r.prediction;
            let design = design_name(&p.design);
            let _ = write!(out, "  {design} {} {}", p.faults, p.property);
            if !p.why.is_empty() {
                let _ = write!(out, " (predicted because: {})", p.why);
            }
            out.push('\n');
        }
    }
    out
}

/// SHA-256 (FIPS 180-4), so that a frozen file can be checked with any `sha256sum`.
pub fn sha256(data: &[u8]) -> [u8; 32] {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];
    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];
    let mut msg = data.to_vec();
    let bits = (data.len() as u64).wrapping_mul(8);
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bits.to_be_bytes());
    for block in msg.chunks(64) {
        let mut w = [0u32; 64];
        for (i, word) in block.chunks(4).enumerate() {
            w[i] = u32::from_be_bytes([word[0], word[1], word[2], word[3]]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = h;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ (!e & g);
            let t1 = hh
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(maj);
            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(t1);
            d = c;
            c = b;
            b = a;
            a = t1.wrapping_add(t2);
        }
        for (x, y) in h.iter_mut().zip([a, b, c, d, e, f, g, hh]) {
            *x = x.wrapping_add(y);
        }
    }
    let mut out = [0u8; 32];
    for (i, x) in h.iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(&x.to_be_bytes());
    }
    out
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// The current time in UTC, `YYYY-MM-DDTHH:MM:SSZ`.
pub fn utc_now() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    utc(secs)
}

fn utc(secs: u64) -> String {
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    // Civil date from days since 1970-01-01 (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        rem / 3600,
        rem % 3600 / 60,
        rem % 60
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha256_matches_the_standard_vectors() {
        assert_eq!(
            hex(&sha256(b"")),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            hex(&sha256(b"abc")),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(
            hex(&sha256(
                b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"
            )),
            "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"
        );
    }

    #[test]
    fn utc_dates_are_civil_dates() {
        assert_eq!(utc(0), "1970-01-01T00:00:00Z");
        assert_eq!(utc(951_782_400), "2000-02-29T00:00:00Z");
        assert_eq!(utc(1_797_465_600 + 3_661), "2026-12-17T01:01:01Z");
    }

    #[test]
    fn an_inconclusive_run_is_neither_hit_nor_miss() {
        assert_eq!(outcome(Expected::Holds, Computed::Holds), Outcome::Hit);
        assert_eq!(outcome(Expected::Holds, Computed::Fails), Outcome::Miss);
        assert_eq!(
            outcome(Expected::Fails, Computed::Inconclusive),
            Outcome::Open
        );
        assert_eq!(
            outcome(Expected::Conditional, Computed::Conditional),
            Outcome::Hit
        );
        assert_eq!(
            outcome(Expected::Conditional, Computed::Holds),
            Outcome::Miss
        );
    }
}
