//! New versions, from the releases of the project on GitHub. Looked for once a day if the user lets
//! it, and only installed on a click.
use crate::http;
use serde_json::Value;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use windows::Win32::Security::Cryptography::*;

const LATEST: &str = "https://api.github.com/repos/NicolasCayuela/rain-alert-widget/releases/latest";
const FILES: &str = "https://github.com/NicolasCayuela/rain-alert-widget/releases/download/";
const NAME: &str = "rain-widget.exe";

/// Whether to look at all.
static ON: AtomicBool = AtomicBool::new(false);
pub fn allow(on: bool) {
    ON.store(on, Ordering::Relaxed);
}
pub fn allowed() -> bool {
    ON.load(Ordering::Relaxed)
}

#[derive(Clone, Debug, PartialEq)]
pub struct Release {
    pub version: String,
    url: String,
    sha256: String,
}

fn numbers(v: &str) -> Option<[u32; 3]> {
    let mut l = v.trim_start_matches('v').split('.').map(|n| n.parse().ok());
    let out = [l.next()??, l.next()??, l.next()??];
    l.next().is_none().then_some(out)
}
/// The release in an answer of GitHub, if it is newer than `mine` and holds what is needed to check it.
fn read(v: &Value, mine: &str) -> Option<Release> {
    let tag = v["tag_name"].as_str()?;
    if numbers(tag)? <= numbers(mine)? {
        return None;
    }
    let a = v["assets"].as_array()?.iter().find(|a| a["name"] == NAME)?;
    let (url, sha) = (a["browser_download_url"].as_str()?, a["digest"].as_str()?.strip_prefix("sha256:")?);
    (url.starts_with(FILES) && sha.len() == 64).then(|| Release { version: tag.trim_start_matches('v').into(), url: url.into(), sha256: sha.to_lowercase() })
}
/// A version newer than this one.
pub fn look() -> Result<Option<Release>, String> {
    let (s, b) = http::get(LATEST, &[])?;
    if s != 200 {
        return Err(format!("HTTP {s}"));
    }
    Ok(read(&serde_json::from_slice(&b).map_err(|e| e.to_string())?, env!("CARGO_PKG_VERSION")))
}

fn sha256(b: &[u8]) -> Option<String> {
    let mut out = [0u8; 32];
    unsafe { BCryptHash(BCRYPT_SHA256_ALG_HANDLE, None, b, &mut out).ok().ok()? };
    Some(out.iter().map(|b| format!("{b:02x}")).collect())
}
fn beside(end: &str) -> Result<(PathBuf, PathBuf), String> {
    let me = std::env::current_exe().map_err(|e| e.to_string())?;
    let to = me.with_extension(end);
    Ok((me, to))
}
/// Fetch a release and put it in the place of this program, which has to start again afterwards.
pub fn install(r: &Release) -> Result<(), String> {
    let (s, b) = http::get(&r.url, &[])?;
    if s != 200 || !b.starts_with(b"MZ") {
        return Err(format!("HTTP {s}, {} bytes", b.len()));
    }
    if sha256(&b).as_deref() != Some(&r.sha256) {
        return Err("the file is not the one that was published".into());
    }
    let ((me, new), (_, old)) = (beside("new")?, beside("old")?);
    let text = |e: std::io::Error| e.to_string();
    crate::sys::write_safely(&new, &b).map_err(text)?;
    // A running program cannot be written over, but it can be moved out of the way.
    let _ = std::fs::remove_file(&old);
    std::fs::rename(&me, &old).map_err(text)?;
    std::fs::rename(&new, &me).map_err(|e| {
        let _ = std::fs::rename(&old, &me);
        e.to_string()
    })
}
/// Back to the version before, when the new one does not start.
pub fn undo() {
    if let Ok((me, old)) = beside("old") {
        let new = me.with_extension("new");
        if std::fs::rename(&me, &new).is_ok() || !me.exists() {
            let _ = std::fs::rename(&old, &me);
        }
    }
}
/// Remove what the last update left behind.
pub fn clean() {
    for (_, f) in ["old", "new"].into_iter().flat_map(beside) {
        let _ = std::fs::remove_file(f);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn only_newer_and_only_ours() {
        let v = |tag: &str, url: &str, digest: &str| json!({"tag_name": tag, "assets": [{"name": "x.txt"}, {"name": NAME, "browser_download_url": url, "digest": digest}]});
        let (url, sha) = (format!("{FILES}v2.10.0/{NAME}"), format!("sha256:{}", "a".repeat(64)));
        assert_eq!(read(&v("v2.10.0", &url, &sha), "2.9.1").unwrap().version, "2.10.0");
        for (t, u, d, mine) in [("v2.10.0", url.as_str(), sha.as_str(), "2.10.0"), ("v2.9.0", &url, &sha, "2.10.0"), ("v3.0.0", "https://example.com/rain-widget.exe", &sha, "2.0.0"), ("v3.0.0", &url, "", "2.0.0"), ("beta", &url, &sha, "2.0.0")] {
            assert!(read(&v(t, u, d), mine).is_none(), "{t} {u} {d}");
        }
        assert!(read(&Value::Null, "1.0.0").is_none());
    }
    #[test]
    fn known_hash() {
        assert_eq!(sha256(b"abc").unwrap(), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    }
}
