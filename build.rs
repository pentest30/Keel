//! Records the commit Keel is built from (`KEEL_COMMIT`), so that a result can say which
//! Keel computed it. `+modified` when tracked files differ from that commit; `unknown`
//! outside a git checkout or without git.
//!
//! Embeds the web interface (`web/dist`, written by `npm run build` in `web/`) in the
//! binary, file by file with `include_bytes!`. Without `web/dist` the build still succeeds:
//! `keel serve` then shows a page that says how to build the interface. Node is never needed.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn git(args: &[&str]) -> Option<String> {
    let out = Command::new("git").args(args).output().ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
}

fn main() {
    let commit = git(&["rev-parse", "--short=12", "HEAD"]);
    let modified =
        git(&["status", "--porcelain", "--untracked-files=no"]).is_some_and(|s| !s.is_empty());
    let value = match commit {
        Some(c) if modified => format!("{c}+modified"),
        Some(c) => c,
        None => "unknown".to_string(),
    };
    println!("cargo:rustc-env=KEEL_COMMIT={value}");
    // Rerun when the sources change (a modified tree) or when HEAD moves (a commit, a
    // checkout). In a worktree, HEAD is in the worktree's git dir and the branch in the
    // common dir.
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=Cargo.toml");
    println!("cargo:rerun-if-changed=src");
    println!("cargo:rerun-if-changed=tests");
    if let Some(dir) = git(&["rev-parse", "--absolute-git-dir"]) {
        println!("cargo:rerun-if-changed={dir}/HEAD");
        println!("cargo:rerun-if-changed={dir}/index");
    }
    if let (Some(common), Some(branch)) = (
        git(&["rev-parse", "--path-format=absolute", "--git-common-dir"]),
        git(&["symbolic-ref", "-q", "HEAD"]),
    ) {
        println!("cargo:rerun-if-changed={common}/{branch}");
        println!("cargo:rerun-if-changed={common}/packed-refs");
    }
    embed_web();
}

/// Writes `$OUT_DIR/web_assets.rs`: the files of `web/dist`, each by its path under it.
fn embed_web() {
    let root = PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").expect("set by cargo"));
    let dist = root.join("web").join("dist");
    let out = PathBuf::from(std::env::var_os("OUT_DIR").expect("set by cargo"));
    // A path that does not exist would make cargo run this script, and build keel again, on
    // every call: watch `web/dist` when it is there, and `web` (its sources, small without
    // `node_modules`) for it to appear.
    if dist.is_dir() {
        println!("cargo:rerun-if-changed={}", dist.display());
    } else {
        println!("cargo:rerun-if-changed={}", root.join("web").display());
    }

    let mut files = Vec::new();
    if dist.join("index.html").is_file() {
        collect(&dist, &dist, &mut files);
    }
    files.sort();
    let mut code = String::from(
        "/// The files of the web interface, by their path under `web/dist`.\n\
         pub static WEB_FILES: &[(&str, &[u8])] = &[\n",
    );
    for (path, file) in &files {
        let file = file.display().to_string();
        code.push_str(&format!("    ({path:?}, include_bytes!({file:?})),\n"));
    }
    code.push_str("];\n");
    fs::write(out.join("web_assets.rs"), code).expect("OUT_DIR is writable");
}

/// The files under `dir`, each with its path under `base` written with `/`.
fn collect(base: &Path, dir: &Path, files: &mut Vec<(String, PathBuf)>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for e in entries.flatten() {
        let p = e.path();
        if p.is_dir() {
            collect(base, &p, files);
        } else if let Ok(rel) = p.strip_prefix(base) {
            let rel: Vec<String> = rel
                .components()
                .map(|c| c.as_os_str().to_string_lossy().into_owned())
                .collect();
            files.push((rel.join("/"), p));
        }
    }
}
