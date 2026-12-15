//! Downloads: croc when it's missing, and new versions of this app from its GitHub releases.
//! Uses curl and tar, which ship with Windows 10+, macOS and Linux.
use std::path::PathBuf;
use std::process::Command;

pub const REPO: &str = "WhoaThatsDak/croc-transfer";

pub fn quiet(cmd: &mut Command) -> &mut Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // no console window
    }
    cmd
}

fn bin_dir() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA").or_else(|| std::env::var_os("HOME")).map(PathBuf::from).unwrap_or_default();
    base.join("CrocTransfer").join("bin")
}

/// The croc we downloaded ourselves wins; otherwise whatever is on PATH.
pub fn croc_path() -> PathBuf {
    let own = bin_dir().join(if cfg!(windows) { "croc.exe" } else { "croc" });
    if own.exists() { own } else { PathBuf::from("croc") }
}

/// "11.6.0" from `croc version 11.6.0` (older builds print `v10.x`); None when croc won't run.
pub fn croc_version() -> Option<String> {
    let o = quiet(Command::new(croc_path()).arg("--version")).output().ok()?;
    if !o.status.success() {
        return None;
    }
    String::from_utf8_lossy(&o.stdout).split_whitespace().last().map(|s| s.trim_start_matches('v').to_string())
}

fn http_get(url: &str) -> Result<String, String> {
    let out = quiet(Command::new("curl").args(["-sSfL", "-H", "User-Agent: croc-transfer", url]))
        .output()
        .map_err(|e| format!("couldn't run curl: {e}"))?;
    if !out.status.success() {
        return Err(format!("download failed: {}", String::from_utf8_lossy(&out.stderr).trim()));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

fn download(url: &str, dest: &std::path::Path) -> Result<(), String> {
    let out = quiet(Command::new("curl").args(["-sSfL", "-H", "User-Agent: croc-transfer", "-o"]).arg(dest).arg(url))
        .output()
        .map_err(|e| format!("couldn't run curl: {e}"))?;
    if out.status.success() { Ok(()) } else { Err(format!("download failed: {}", String::from_utf8_lossy(&out.stderr).trim())) }
}

/// First string value after `"key"` in a JSON text. shortcut: no real JSON parser, fine for GitHub's release API.
pub fn json_str(body: &str, key: &str) -> Option<String> {
    let after = &body[body.find(&format!("\"{key}\""))? + key.len() + 2..];
    let start = after.find('"')? + 1;
    Some(after[start..start + after[start..].find('"')?].to_string())
}

pub fn asset_urls(body: &str) -> Vec<String> {
    body.split("\"browser_download_url\"").skip(1).filter_map(|s| json_str(&format!("\"x\"{s}"), "x")).collect()
}

pub fn newer(tag: &str, current: &str) -> bool {
    let nums = |s: &str| s.trim_start_matches('v').split('.').map(|p| p.parse::<u32>().unwrap_or(0)).collect::<Vec<_>>();
    nums(tag) > nums(current)
}

/// Installs croc when it's missing, or replaces it when a newer release is out.
/// Ok(Some(version)) when something was downloaded, Ok(None) when croc is already up to date.
pub fn update_croc() -> Result<Option<String>, String> {
    let current = croc_version();
    if !cfg!(windows) {
        // shortcut: auto-install is Windows only
        return if current.is_some() { Ok(None) } else { Err("croc is missing. Install it from https://github.com/schollz/croc".into()) };
    }
    let body = http_get("https://api.github.com/repos/schollz/croc/releases/latest")?;
    let tag = json_str(&body, "tag_name").ok_or("couldn't read croc's latest version")?;
    if current.as_deref().is_some_and(|v| !newer(&tag, v)) {
        return Ok(None);
    }
    let want = if cfg!(target_arch = "aarch64") { "_Windows-ARM64.zip" } else { "_Windows-64bit.zip" };
    let urls = asset_urls(&body);
    let url = urls.iter().find(|u| u.ends_with(want)).ok_or("no croc download for this computer")?;
    let sums_url = urls.iter().find(|u| u.ends_with("_checksums.txt")).ok_or("croc's release has no checksums, so it wasn't installed")?;
    let expected = expected_hash(&http_get(sums_url)?, url.rsplit('/').next().unwrap_or("")).ok_or("croc's checksum list doesn't mention this download")?;
    let dir = bin_dir();
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let zip = dir.join("croc.zip");
    download(url, &zip)?;
    verify(&zip, &expected)?;
    let ok = quiet(Command::new("tar").arg("-xf").arg(&zip).arg("-C").arg(&dir)).status().map(|s| s.success()).unwrap_or(false);
    let _ = std::fs::remove_file(&zip);
    // unpacking fails if croc.exe is busy with a transfer right now
    if ok && croc_version().is_some() { Ok(Some(tag)) } else { Err("croc downloaded but couldn't be unpacked (is a transfer still running?)".into()) }
}

/// Ok(Some(version)) when a new version was installed and needs a restart.
pub fn update_app() -> Result<Option<String>, String> {
    let body = http_get(&format!("https://api.github.com/repos/{REPO}/releases/latest"))?;
    let tag = json_str(&body, "tag_name").ok_or("no releases published yet")?;
    if !newer(&tag, env!("CARGO_PKG_VERSION")) {
        return Ok(None);
    }
    let urls = asset_urls(&body);
    let url = urls.iter().find(|u| u.ends_with("/croc-transfer.exe")).ok_or("the new release has no Windows download")?;
    let sum_url = urls.iter().find(|u| u.ends_with("/croc-transfer.exe.sha256")).ok_or("the new release has no SHA-256 checksum, so it wasn't installed")?;
    let expected = expected_hash(&http_get(sum_url)?, "croc-transfer.exe").ok_or("couldn't read the release's SHA-256 checksum")?;
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let new = exe.with_extension("new");
    download(url, &new)?;
    verify(&new, &expected)?;
    // Windows lets a running program be renamed but not overwritten.
    let old = exe.with_extension("old");
    let _ = std::fs::remove_file(&old);
    std::fs::rename(&exe, &old).map_err(|e| e.to_string())?;
    if let Err(e) = std::fs::rename(&new, &exe) {
        let _ = std::fs::rename(&old, &exe); // put the working version back
        return Err(e.to_string());
    }
    Ok(Some(tag))
}

/// SHA-256 of a file as lowercase hex, using certutil (built into Windows).
fn sha256(path: &std::path::Path) -> Result<String, String> {
    let out = quiet(Command::new("certutil").arg("-hashfile").arg(path).arg("SHA256")).output().map_err(|e| format!("couldn't run certutil: {e}"))?;
    // older Windows prints the hash with spaces between bytes
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .map(|l| l.replace(' ', "").to_lowercase())
        .find(|l| l.len() == 64 && l.chars().all(|c| c.is_ascii_hexdigit()))
        .ok_or_else(|| "couldn't compute the download's checksum".into())
}

fn verify_sha256(path: &std::path::Path, expected: &str) -> Result<(), String> {
    let got = sha256(path)?;
    if got.eq_ignore_ascii_case(expected.trim()) { Ok(()) } else { Err("the download's SHA-256 checksum doesn't match, so it was thrown away".into()) }
}

/// Checks a download and deletes it when it doesn't match.
fn verify(path: &std::path::Path, expected: &str) -> Result<(), String> {
    let r = verify_sha256(path, expected);
    if r.is_err() {
        let _ = std::fs::remove_file(path);
    }
    r
}

/// The hash for `name` in a checksum file: `<sha256>  <name>` lines (sha256sum style, `*name` too),
/// or a file holding just the hash.
pub fn expected_hash(text: &str, name: &str) -> Option<String> {
    let is_hash = |s: &str| s.len() == 64 && s.chars().all(|c| c.is_ascii_hexdigit());
    text.lines().find_map(|l| {
        let mut t = l.split_whitespace();
        let (h, n) = (t.next()?, t.next());
        (is_hash(h) && n.is_none_or(|n| n.trim_start_matches('*') == name)).then(|| h.to_lowercase())
    })
}

pub fn cleanup_old() {
    if let Ok(exe) = std::env::current_exe() {
        let _ = std::fs::remove_file(exe.with_extension("old"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn parses_release_json() {
        let body = r#"{"tag_name": "v1.2.0","assets":[{"browser_download_url":"https://x/a.zip"},{"browser_download_url": "https://x/croc-transfer.exe"}]}"#;
        assert_eq!(json_str(body, "tag_name").as_deref(), Some("v1.2.0"));
        assert_eq!(asset_urls(body), vec!["https://x/a.zip", "https://x/croc-transfer.exe"]);
        assert!(newer("v1.10.0", "1.9.3") && !newer("v0.1.0", "0.1.0"));
    }

    #[cfg(windows)]
    #[test]
    fn checks_sha256() {
        let p = std::env::temp_dir().join("croc-transfer-sha-test.txt");
        std::fs::write(&p, "abc").unwrap();
        assert!(verify_sha256(&p, "BA7816BF8F01CFEA414140DE5DAE2223B00361A396177A9CB410FF61F20015AD").is_ok());
        assert!(verify_sha256(&p, &"0".repeat(64)).is_err());
        let h = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        assert_eq!(expected_hash(&format!("{}  other.zip\n{h}  croc_Windows-64bit.zip\n", "1".repeat(64)), "croc_Windows-64bit.zip").as_deref(), Some(h));
        assert_eq!(expected_hash(&format!("{}\n", h.to_uppercase()), "croc-transfer.exe").as_deref(), Some(h));
        assert_eq!(expected_hash(&format!("{h} *croc-transfer.exe"), "croc-transfer.exe").as_deref(), Some(h));
        assert!(expected_hash("nothing here", "x").is_none());
        let _ = std::fs::remove_file(&p);
    }
}
