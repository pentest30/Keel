//! Dossiers, read by the web interface (`keel serve --dossiers <dir>`).
//!
//! A dossier is a directory outside Keel's repository, described by its `dossier.json`:
//! its title, the code bases its sources cite (a clone for the main code base, and one
//! for each named repository), its sources file, its run reports, its predictions and its
//! annotations. Every path in it is relative to the dossier or absolute.
//!
//! The API is read-only. It serves a report as the engine wrote it, and the lines of a
//! citation: the client names a citation of the sources file by its id (`<fact>/<n>`),
//! never a path, so only what is cited can be read, at the revision it is cited at.

use crate::evidence::Evidence;
use crate::sketch_report::{Citation, citations, digest, find_citation};
use crate::sourcing::{
    Location, ReadFailure, Sources, check_citation, check_citations, git_show, locate,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

/// The file that makes a directory a dossier.
pub const DOSSIER_FILE: &str = "dossier.json";

/// Lines shown around a citation's lines.
pub const CONTEXT_LINES: usize = 3;

/// A `dossier.json`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Dossier {
    pub title: String,
    /// The main code base: the one a citation's plain path is read in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub codebase: Option<Codebase>,
    /// A clone for each repository the sources name (`<name>@<revision>:<path>`).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub repositories: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sources: Option<String>,
    /// Run reports (`keel sketch … --report <file>`).
    #[serde(default)]
    pub reports: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub predictions: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub annotations: Option<String>,
    /// Designs the dossier recommends, by code.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub recommended: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Codebase {
    pub name: String,
    pub path: String,
}

/// The annotations file: what the analyst wrote about steps of counterexamples. The
/// interface shows them as the analyst's, never as Keel's.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Annotations {
    #[serde(default)]
    pub annotations: Vec<Annotation>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Annotation {
    pub design: String,
    pub scenario: String,
    /// The set of values of the hypotheses (`none`, a key, `a+b`); any set when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub set: Option<String>,
    /// The step, counted from 1 as the interface numbers them.
    pub step: u32,
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub author: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub date: Option<String>,
}

/// What a request gets: JSON built here, or a file served as it is.
#[derive(Debug)]
pub enum Body {
    Json(Value),
    File(Vec<u8>),
}

/// An error, with its HTTP status.
pub type Failure = (u16, String);

/// The directory of dossiers the server was started with, if any.
#[derive(Clone, Debug)]
pub struct Dossiers {
    pub root: PathBuf,
}

/// One dossier as found on disk.
struct Found {
    id: String,
    dir: PathBuf,
}

impl Found {
    fn read(&self) -> Result<Dossier, String> {
        let path = self.dir.join(DOSSIER_FILE);
        let text = std::fs::read_to_string(&path).map_err(|e| format!("{DOSSIER_FILE}: {e}"))?;
        serde_json::from_str(text.strip_prefix('\u{feff}').unwrap_or(&text))
            .map_err(|e| format!("{DOSSIER_FILE}: {e}"))
    }
    fn path(&self, p: &str) -> PathBuf {
        let p = Path::new(p);
        if p.is_absolute() {
            p.to_path_buf()
        } else {
            self.dir.join(p)
        }
    }
}

/// A report's id: its file name without `.json`, then without `.report`.
pub fn report_id(file: &str) -> String {
    let name = Path::new(file)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let name = name.strip_suffix(".json").unwrap_or(&name);
    name.strip_suffix(".report").unwrap_or(name).to_string()
}

/// The head of a report: what a list of reports shows. The rest of the file is skipped.
#[derive(Deserialize)]
struct Head {
    schema: u32,
    identity: HeadIdentity,
    #[serde(default)]
    reference: Option<String>,
    sets: Vec<HeadSet>,
    designs: Vec<Value>,
    scenarios: Vec<Value>,
}

#[derive(Deserialize)]
struct HeadIdentity {
    sketch: String,
    as_built: String,
    created_at: String,
    max_states: u64,
    #[serde(default)]
    sources: Option<HeadSources>,
}

#[derive(Deserialize)]
struct HeadSources {
    digest: String,
}

#[derive(Deserialize, Serialize)]
struct HeadSet {
    id: String,
    label: String,
    role: String,
}

impl Dossiers {
    fn list(&self) -> Vec<Found> {
        let Ok(entries) = std::fs::read_dir(&self.root) else {
            return Vec::new();
        };
        let mut out: Vec<Found> = entries
            .filter_map(Result::ok)
            .map(|e| e.path())
            .filter(|p| p.join(DOSSIER_FILE).is_file())
            .filter_map(|dir| {
                let id = dir.file_name()?.to_str()?.to_string();
                Some(Found { id, dir })
            })
            .collect();
        out.sort_by(|a, b| a.id.cmp(&b.id));
        out
    }

    fn find(&self, id: &str) -> Result<Found, Failure> {
        self.list()
            .into_iter()
            .find(|f| f.id == id)
            .ok_or_else(|| (404, format!("no dossier '{id}'")))
    }
}

/// The sources file of a dossier, with its digest.
fn sources(f: &Found, d: &Dossier) -> Result<Option<(Sources, String)>, Failure> {
    let Some(file) = &d.sources else {
        return Ok(None);
    };
    let bytes = std::fs::read(f.path(file))
        .map_err(|e| (500, format!("cannot read the sources file: {e}")))?;
    let text = String::from_utf8_lossy(&bytes);
    let s: Sources = serde_json::from_str(text.strip_prefix('\u{feff}').unwrap_or(&text))
        .map_err(|e| (500, format!("the sources file is not valid: {e}")))?;
    Ok(Some((s, digest(&bytes))))
}

fn report_head(path: &Path) -> Result<Head, String> {
    let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    serde_json::from_reader(std::io::BufReader::new(file)).map_err(|e| e.to_string())
}

fn report_summary(f: &Found, file: &str, sources_digest: Option<&str>) -> Value {
    let id = report_id(file);
    match report_head(&f.path(file)) {
        Ok(h) => {
            let digest = h.identity.sources.as_ref().map(|s| s.digest.clone());
            json!({
                "id": id,
                "schema": h.schema,
                "sketch": h.identity.sketch,
                "as_built": h.identity.as_built,
                "created_at": h.identity.created_at,
                "max_states": h.identity.max_states,
                "designs": h.designs.len(),
                "scenarios": h.scenarios.len(),
                "sets": h.sets,
                "reference": h.reference,
                "sources_digest": digest,
                // Whether the report's citations are the dossier's: excerpts are served
                // only then.
                "sources_match": digest.is_some() && digest.as_deref() == sources_digest,
            })
        }
        Err(e) => json!({ "id": id, "error": e }),
    }
}

fn latest(reports: &[Value]) -> Value {
    reports
        .iter()
        .filter(|r| r.get("error").is_none())
        .max_by(|a, b| a["created_at"].as_str().cmp(&b["created_at"].as_str()))
        .map(|r| json!({ "id": r["id"], "created_at": r["created_at"] }))
        .unwrap_or(Value::Null)
}

fn summaries(f: &Found, d: &Dossier) -> Vec<Value> {
    let digest = sources(f, d).ok().flatten().map(|(_, dg)| dg);
    let mut seen = Vec::new();
    d.reports
        .iter()
        .filter(|file| {
            let id = report_id(file);
            let new = !seen.contains(&id);
            seen.push(id);
            new
        })
        .map(|file| report_summary(f, file, digest.as_deref()))
        .collect()
}

fn list(ds: Option<&Dossiers>) -> Value {
    let Some(ds) = ds else {
        return json!({ "configured": false, "dossiers": [] });
    };
    let items: Vec<Value> = ds
        .list()
        .iter()
        .map(|f| match f.read() {
            Ok(d) => {
                let reports = summaries(f, &d);
                let revision = sources(f, &d)
                    .ok()
                    .flatten()
                    .and_then(|(s, _)| s.commit.clone());
                json!({
                    "id": f.id,
                    "title": d.title,
                    "codebase": d.codebase.as_ref().map(|c| &c.name),
                    "revision": revision,
                    "reports": reports.len(),
                    "latest": latest(&reports),
                })
            }
            Err(e) => json!({ "id": f.id, "error": e }),
        })
        .collect();
    json!({ "configured": true, "dossiers": items })
}

fn get(f: &Found) -> Result<Value, Failure> {
    let d = f.read().map_err(|e| (500, e))?;
    let src = sources(f, &d)?;
    let reports = summaries(f, &d);
    Ok(json!({
        "id": f.id,
        "title": d.title,
        "codebase": d.codebase.as_ref().map(|c| &c.name),
        "repositories": d.repositories.keys().collect::<Vec<_>>(),
        "sources": src.as_ref().map(|(s, dg)| json!({
            "digest": dg,
            "about": s.about,
            "commit": s.commit,
            "citations": citations(s).len(),
        })),
        "recommended": d.recommended,
        "annotations": d.annotations.is_some(),
        "predictions": d.predictions.is_some(),
        "latest": latest(&reports),
        "reports": reports,
        "dossier": d,
    }))
}

fn report(f: &Found, id: &str) -> Result<Vec<u8>, Failure> {
    let d = f.read().map_err(|e| (500, e))?;
    let file = d
        .reports
        .iter()
        .find(|r| report_id(r) == id)
        .ok_or_else(|| (404, format!("no report '{id}' in dossier '{}'", f.id)))?;
    std::fs::read(f.path(file)).map_err(|e| (500, format!("cannot read report '{id}': {e}")))
}

/// The lines of a citation, and `CONTEXT_LINES` around them, at its revision.
fn excerpt(f: &Found, q: &HashMap<String, String>) -> Result<Value, Failure> {
    let id = q
        .get("citation")
        .ok_or_else(|| (400, "missing ?citation=<fact>/<n>".to_string()))?;
    let d = f.read().map_err(|e| (500, e))?;
    let (s, dg) = sources(f, &d)?
        .ok_or_else(|| (404, format!("dossier '{}' declares no sources file", f.id)))?;
    // A report's citation ids are those of the sources it was computed with.
    if let Some(r) = q.get("report") {
        let file = d
            .reports
            .iter()
            .find(|x| report_id(x) == *r)
            .ok_or_else(|| (404, format!("no report '{r}' in dossier '{}'", f.id)))?;
        let theirs = report_head(&f.path(file))
            .map_err(|e| (500, e))?
            .identity
            .sources
            .map(|s| s.digest);
        if theirs.as_deref() != Some(dg.as_str()) {
            return Err((
                409,
                format!(
                    "report '{r}' was not computed with the dossier's sources file: its citations may not be these"
                ),
            ));
        }
    }
    let (_, e) = find_citation(&s, id).ok_or_else(|| (404, format!("unknown citation '{id}'")))?;
    let citation: Citation = citations(&s)
        .into_iter()
        .find(|c| c.id == *id)
        .ok_or_else(|| (404, format!("unknown citation '{id}'")))?;
    // Read when there are lines to show: the check says why otherwise.
    let file = match (e.line, locate(&e.source, s.commit.as_deref())) {
        (Some(_), Ok(at)) => read_cited(f, &d, at.repo.as_deref(), &at.rev, &at.path),
        _ => Err(ReadFailure::NoClone),
    };
    Ok(excerpt_of(citation, e, s.commit.as_deref(), file))
}

/// Reads a cited file in the clone the dossier declares for its repository.
fn read_cited(
    f: &Found,
    d: &Dossier,
    repo: Option<&str>,
    rev: &str,
    path: &str,
) -> Result<String, ReadFailure> {
    let dir = match repo {
        None => d.codebase.as_ref().map(|c| c.path.as_str()),
        Some(n) => d.repositories.get(n).map(String::as_str),
    }
    .ok_or(ReadFailure::NoClone)?;
    git_show(&f.path(dir), rev, path)
}

/// A citation's check, and its lines with `CONTEXT_LINES` around them when it names lines
/// and its file was read.
fn excerpt_of(
    citation: Citation,
    e: &Evidence,
    commit: Option<&str>,
    file: Result<String, ReadFailure>,
) -> Value {
    let at = e.line.and_then(|_| locate(&e.source, commit).ok());
    let check = check_citation(
        &citation.fact,
        citation.index as usize,
        e,
        commit,
        &mut |_: Option<&str>, _: &str, _: &str| file.clone(),
    );
    let shown = match (e.line, &at, &file) {
        (Some(line), Some(_), Ok(text)) => {
            let lines: Vec<&str> = text.lines().collect();
            let end = e.end_line.unwrap_or(line).max(line) as usize;
            let first = (line as usize).saturating_sub(CONTEXT_LINES).max(1);
            let last = (end + CONTEXT_LINES).min(lines.len());
            let shown: Vec<&str> = if first <= last {
                lines[first - 1..last].to_vec()
            } else {
                Vec::new()
            };
            Some((first, shown, json!({ "from": line, "to": end })))
        }
        _ => None,
    };
    let (first, lines, highlight) = match shown {
        Some((first, lines, highlight)) => (json!(first), lines, highlight),
        None => (Value::Null, Vec::new(), Value::Null),
    };
    json!({
        "citation": citation,
        "repository": at.as_ref().and_then(|a| a.repo.clone()),
        "revision": at.as_ref().map(|a| &a.rev),
        "path": at.as_ref().map(|a| &a.path),
        "language": at.as_ref().and_then(|a| language(&a.path)),
        "first": first,
        "lines": lines,
        "highlight": highlight,
        "quote": e.quote,
        // Where the quote is: at its lines (=), elsewhere in the file (≈), nowhere (∅),
        // or not checked (◌). The same check as `keel sources check`.
        "state": check.state,
        "check": check,
    })
}

/// The sources file checked, as `keel sources check --json` checks it: each citation's
/// state, and for each repository the sources cite, the revisions cited and the commits
/// of the clone's HEAD since each. No clone's path is in it.
fn sources_check(f: &Found) -> Result<Value, Failure> {
    let d = f.read().map_err(|e| (500, e))?;
    let Some((s, dg)) = sources(f, &d)? else {
        return Ok(json!({ "sources": null, "codebases": [], "checks": [] }));
    };
    let checks = check_citations(&s, &mut |repo: Option<&str>, rev: &str, path: &str| {
        read_cited(f, &d, repo, rev, path)
    });
    // The revisions of the citations that name lines in a repository, the code base first.
    let mut cited: BTreeMap<Option<String>, Vec<String>> = BTreeMap::new();
    let items = s
        .evidence
        .values()
        .chain(s.contradicted_by.values())
        .flatten();
    for e in items.filter(|e| e.line.is_some()) {
        if let Ok(at) = locate(&e.source, s.commit.as_deref()) {
            let revs = cited.entry(at.repo).or_default();
            if !revs.contains(&at.rev) {
                revs.push(at.rev);
            }
        }
    }
    let codebases: Vec<Value> = cited
        .into_iter()
        .map(|(repo, revs)| {
            let (name, dir) = match &repo {
                None => (
                    d.codebase.as_ref().map(|c| c.name.clone()),
                    d.codebase.as_ref().map(|c| f.path(&c.path)),
                ),
                Some(n) => (Some(n.clone()), d.repositories.get(n).map(|p| f.path(p))),
            };
            let revisions: Vec<Value> = revs
                .into_iter()
                .map(|rev| {
                    let at = Location {
                        repo: repo.clone(),
                        rev,
                        path: String::new(),
                    };
                    match commits_since(dir.as_deref(), &at) {
                        Ok(n) => json!({ "revision": at.rev, "commits_since": n }),
                        Err(reason) => {
                            json!({ "revision": at.rev, "commits_since": null, "reason": reason })
                        }
                    }
                })
                .collect();
            json!({ "repository": repo, "name": name, "revisions": revisions })
        })
        .collect();
    Ok(json!({
        "sources": { "about": s.about, "commit": s.commit, "digest": dg },
        "codebases": codebases,
        "checks": checks,
    }))
}

/// The commits of the clone's HEAD since a revision, as the clone is: never fetched.
fn commits_since(dir: Option<&Path>, at: &Location) -> Result<u64, String> {
    let dir = dir.ok_or_else(|| ReadFailure::NoClone.reason(at))?;
    let git = |args: &[&str]| {
        std::process::Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(args)
            .output()
            .map_err(|e| ReadFailure::Git(e.kind().to_string()).reason(at))
    };
    if !dir.is_dir() || !git(&["rev-parse", "--git-dir"])?.status.success() {
        return Err(ReadFailure::NotAClone.reason(at));
    }
    let rev = at.rev.as_str();
    let commit = format!("{rev}^{{commit}}");
    if rev.starts_with('-')
        || !git(&["rev-parse", "--verify", "--quiet", &commit])?
            .status
            .success()
    {
        return Err(ReadFailure::UnknownRevision.reason(at));
    }
    match git(&["merge-base", "--is-ancestor", rev, "HEAD"])?
        .status
        .code()
    {
        Some(0) => {}
        Some(1) => {
            return Err(format!(
                "revision '{rev}' is not an ancestor of the clone's HEAD"
            ));
        }
        _ => {
            return Err(format!(
                "git could not compare revision '{rev}' with the clone's HEAD"
            ));
        }
    }
    let out = git(&["rev-list", "--count", &format!("{rev}..HEAD")])?;
    String::from_utf8_lossy(&out.stdout)
        .trim()
        .parse()
        .map_err(|_| format!("git could not count the commits since revision '{rev}'"))
}

/// The language of a file, for highlighting, from its extension.
fn language(path: &str) -> Option<&'static str> {
    let ext = Path::new(path).extension()?.to_str()?.to_ascii_lowercase();
    Some(match ext.as_str() {
        "ts" | "tsx" | "mts" | "cts" => "typescript",
        "js" | "jsx" | "mjs" | "cjs" => "javascript",
        "rs" => "rust",
        "cs" => "csharp",
        "java" => "java",
        "kt" | "kts" => "kotlin",
        "go" => "go",
        "py" => "python",
        "rb" => "ruby",
        "json" => "json",
        "yml" | "yaml" => "yaml",
        "sql" => "sql",
        "md" => "markdown",
        "xml" | "csproj" => "xml",
        "sh" => "bash",
        _ => return None,
    })
}

fn annotations(f: &Found) -> Result<Value, Failure> {
    let d = f.read().map_err(|e| (500, e))?;
    let Some(file) = &d.annotations else {
        return Ok(json!({ "annotations": [] }));
    };
    let path = f.path(file);
    if !path.exists() {
        return Ok(json!({ "annotations": [] }));
    }
    let text = std::fs::read_to_string(&path)
        .map_err(|e| (500, format!("cannot read the annotations: {e}")))?;
    let a: Annotations = serde_json::from_str(text.strip_prefix('\u{feff}').unwrap_or(&text))
        .map_err(|e| (500, format!("the annotations file is not valid: {e}")))?;
    Ok(serde_json::to_value(a).unwrap())
}

/// `GET /api/dossiers…`: `seg` is the path after `dossiers`.
pub fn api(
    ds: Option<&Dossiers>,
    seg: &[&str],
    q: &HashMap<String, String>,
) -> Result<Body, Failure> {
    let found = |id: &str| {
        ds.ok_or_else(|| (404, "the server was started without --dossiers".to_string()))?
            .find(id)
    };
    match seg {
        [] => Ok(Body::Json(list(ds))),
        [id] => Ok(Body::Json(get(&found(id)?)?)),
        [id, "reports", r] => Ok(Body::File(report(&found(id)?, r)?)),
        [id, "excerpt"] => Ok(Body::Json(excerpt(&found(id)?, q)?)),
        [id, "sources"] => Ok(Body::Json(sources_check(&found(id)?)?)),
        [id, "annotations"] => Ok(Body::Json(annotations(&found(id)?)?)),
        _ => Err((404, "no such resource".into())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn report_ids_drop_their_extensions() {
        assert_eq!(report_id("reports/presence-2.report.json"), "presence-2");
        assert_eq!(report_id("C:/x/run.json"), "run");
        assert_eq!(report_id("run"), "run");
    }

    fn evidence(line: Option<u32>, end_line: Option<u32>, quote: Option<&str>) -> Evidence {
        Evidence {
            source: "src/a.ts".into(),
            line,
            end_line,
            quote: quote.map(str::to_string),
            note: None,
        }
    }

    /// The excerpt of `e`, the `step.x/0` citation of sources at `v1`, in a file whose text
    /// is `text` (`None`: it could not be read).
    fn excerpt(e: &Evidence, text: Option<&str>) -> Value {
        let c = Citation {
            id: "step.x/0".into(),
            fact: "step.x".into(),
            index: 0,
            source: e.source.clone(),
            line: e.line,
            end_line: e.end_line,
            note: None,
            text: String::new(),
        };
        let file = text.map(str::to_string).ok_or(ReadFailure::NotAtRevision);
        excerpt_of(c, e, Some("v1"), file)
    }

    #[test]
    fn an_excerpt_holds_the_lines_and_their_context() {
        let text = (1..=20)
            .map(|i| format!("line {i}"))
            .collect::<Vec<_>>()
            .join("\n");
        let v = excerpt(
            &evidence(Some(10), Some(11), Some("line 10 line 11")),
            Some(&text),
        );
        assert_eq!(v["first"], 7);
        assert_eq!(v["lines"].as_array().unwrap().len(), 8);
        assert_eq!(v["lines"][0], "line 7");
        assert_eq!(v["highlight"]["to"], 11);
        assert_eq!(v["revision"], "v1");
        assert_eq!(v["state"], "found");
        assert_eq!(v["check"]["state"], "found");
        assert_eq!(v["check"]["id"], "step.x/0");
        assert_eq!(v["language"], "typescript");
    }

    #[test]
    fn an_excerpt_near_the_edges_stays_in_the_file() {
        let v = excerpt(&evidence(Some(1), Some(9), Some("a")), Some("a\nb\nc"));
        assert_eq!(v["first"], 1);
        assert_eq!(v["lines"].as_array().unwrap().len(), 3);
        // The quote is in the file, not within lines 1-9 it does not have.
        assert_eq!(v["state"], "elsewhere");
        assert_eq!(v["check"]["lines"], json!([1]));
    }

    #[test]
    fn an_unreadable_citation_gives_its_reason_and_the_lines_it_can() {
        let v = excerpt(&evidence(None, None, Some("a")), Some("a"));
        assert_eq!(v["state"], "unreadable");
        assert_eq!(v["check"]["detail"], "the citation names no line");
        assert_eq!(v["lines"], json!([]));
        assert_eq!(
            (&v["first"], &v["highlight"], &v["revision"]),
            (&Value::Null, &Value::Null, &Value::Null)
        );
        let v = excerpt(&evidence(Some(2), None, Some("b")), None);
        assert_eq!(v["state"], "unreadable");
        assert_eq!(
            v["check"]["detail"],
            "src/a.ts is not in revision 'v1' of the code base"
        );
        assert_eq!(v["lines"], json!([]));
        // A line without a quote: nothing to look for, but the lines are shown.
        let v = excerpt(&evidence(Some(2), None, None), Some("a\nb\nc"));
        assert_eq!(v["state"], "unreadable");
        assert_eq!(v["highlight"]["from"], 2);
        assert_eq!(v["lines"].as_array().unwrap().len(), 3);
    }
}
