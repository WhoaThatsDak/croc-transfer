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
    let url = asset_urls(&body).into_iter().find(|u| u.ends_with(want)).ok_or("no croc download for this computer")?;
    let dir = bin_dir();
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let zip = dir.join("croc.zip");
    download(&url, &zip)?;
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
    let url = asset_urls(&body).into_iter().find(|u| u.ends_with(".exe")).ok_or("the new release has no Windows download")?;
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let new = exe.with_extension("new");
    download(&url, &new)?;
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
}
