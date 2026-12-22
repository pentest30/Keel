//! The web interface `keel serve` serves: the one `build.rs` embedded from `web/dist` (at
//! `/`, its files under `/assets/`, a deep link `/d/…` or `/r/…` rendering its `index.html`), and the
//! previous one, `ui/`, under `/classic/`. Without `web/dist` at build time, `/` is a page
//! that says how to build the interface.

include!(concat!(env!("OUT_DIR"), "/web_assets.rs"));

/// The page `/` shows when the binary was built without `web/dist`.
pub const FALLBACK_HTML: &str = include_str!("web_fallback.html");

/// The previous interface, served under `/classic/`.
pub const CLASSIC_HTML: &str = include_str!("../ui/index.html");
pub const CLASSIC_JS: &str = include_str!("../ui/app.js");
pub const CLASSIC_CSS: &str = include_str!("../ui/style.css");

/// The placeholder of `web/index.html` that each response replaces by a fresh nonce, which
/// the Content-Security-Policy allows for the `<style>` elements the interface adds.
pub const NONCE_PLACEHOLDER: &str = "__KEEL_CSP_NONCE__";

/// Whether the binary embeds the web interface.
pub fn embedded() -> bool {
    file("index.html").is_some()
}

/// A file of the embedded interface, by its path under `web/dist`.
pub fn file(path: &str) -> Option<&'static [u8]> {
    WEB_FILES
        .iter()
        .find(|(p, _)| *p == path)
        .map(|(_, bytes)| *bytes)
}

/// The Content-Type of a file of the interface, from its extension.
pub fn content_type(path: &str) -> &'static str {
    let ext = path.rsplit_once('.').map(|(_, e)| e).unwrap_or("");
    match ext {
        "html" => "text/html; charset=utf-8",
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "json" | "map" => "application/json",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "ico" => "image/x-icon",
        "woff2" => "font/woff2",
        "txt" => "text/plain; charset=utf-8",
        _ => "application/octet-stream",
    }
}

/// A fresh nonce for one response, from std alone: SipHash under the random keys of a new
/// `RandomState`, over the time.
pub fn nonce() -> String {
    use std::hash::{BuildHasher, Hasher};
    let keys = std::collections::hash_map::RandomState::new();
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or_default();
    let mut a = keys.build_hasher();
    a.write_u128(now);
    let a = a.finish();
    let mut b = keys.build_hasher();
    b.write_u64(a);
    format!("{a:016x}{:016x}", b.finish())
}
