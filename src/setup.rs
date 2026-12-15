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
    let o = run(Command::new(croc_path()).arg("--version")).ok()?;
    if !o.status.success() {
        return None;
    }
    String::from_utf8_lossy(&o.stdout).split_whitespace().last().map(|s| s.trim_start_matches('v').to_string())
}

/// Windows' own copy of a tool (System32), so a different curl/tar earlier on PATH (e.g. Git's) can't be picked up.
pub fn sys_tool(name: &str) -> PathBuf {
    if cfg!(windows) {
        if let Some(root) = std::env::var_os("SystemRoot") {
            let p = PathBuf::from(root).join("System32").join(format!("{name}.exe"));
            if p.exists() {
                return p;
            }
        }
    }
    PathBuf::from(name)
}

// A stalled connection gives up instead of hanging forever: under 1 KB/s for 20 s aborts, and it retries twice.
const CURL: [&str; 12] = ["-sSfL", "--connect-timeout", "15", "--speed-limit", "1024", "--speed-time", "20", "--retry", "2", "-H", "User-Agent: croc-transfer", "--compressed"];

fn curl(args: &[&std::ffi::OsStr]) -> Result<Vec<u8>, String> {
    let out = run(Command::new(sys_tool("curl")).args(CURL).args(args)).map_err(|e| format!("couldn't run curl: {e}"))?;
    if out.status.success() { Ok(out.stdout) } else { Err(format!("download failed: {}", String::from_utf8_lossy(&out.stderr).trim())) }
}

fn http_get(url: &str) -> Result<String, String> {
    curl(&["--max-time".as_ref(), "30".as_ref(), url.as_ref()]).map(|b| String::from_utf8_lossy(&b).into_owned())
}

fn download(url: &str, dest: &std::path::Path) -> Result<(), String> {
    curl(&["-o".as_ref(), dest.as_os_str(), url.as_ref()]).map(|_| ())
}

/// A file name of our own, so two copies of the app updating at once don't write the same file.
fn temp_name(dir: &std::path::Path, base: &str) -> PathBuf {
    dir.join(format!("{base}.{}.part", std::process::id()))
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

fn latest(repo: &str) -> Result<(String, String), String> {
    let body = http_get(&format!("https://api.github.com/repos/{repo}/releases/latest"))?;
    let tag = json_str(&body, "tag_name").ok_or("no releases published yet")?;
    Ok((tag, body))
}

/// Newer app version on GitHub, if any. Only looks, installs nothing.
pub fn app_newer() -> Result<Option<String>, String> {
    let (tag, _) = latest(REPO)?;
    Ok(newer(&tag, env!("CARGO_PKG_VERSION")).then_some(tag))
}

/// Newer croc on GitHub (or any croc, when it's missing). Only looks, installs nothing.
pub fn croc_newer() -> Result<Option<String>, String> {
    let current = croc_version();
    if !cfg!(windows) {
        return Ok(None); // shortcut: croc updates are Windows only
    }
    let (tag, _) = latest("schollz/croc")?;
    Ok(match current {
        Some(v) if !newer(&tag, &v) => None,
        _ => Some(tag),
    })
}

/// Installs croc when it's missing, or replaces it when a newer release is out.
/// Ok(Some(version)) when something was downloaded, Ok(None) when croc is already up to date.
pub fn update_croc() -> Result<Option<String>, String> {
    let current = croc_version();
    if !cfg!(windows) {
        // shortcut: auto-install is Windows only
        return if current.is_some() { Ok(None) } else { Err("croc is missing. Install it from https://github.com/schollz/croc".into()) };
    }
    let (tag, body) = latest("schollz/croc")?;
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
    let zip = temp_name(&dir, "croc.zip");
    if let Err(e) = download(url, &zip) {
        let _ = std::fs::remove_file(&zip);
        return Err(e);
    }
    verify(&zip, &expected)?;
    let ok = run(Command::new(sys_tool("tar")).arg("-xf").arg(&zip).arg("-C").arg(&dir)).is_ok_and(|o| o.status.success());
    let _ = std::fs::remove_file(&zip);
    // unpacking fails if croc.exe is busy with a transfer right now
    if ok && croc_version().is_some() { Ok(Some(tag)) } else { Err("croc downloaded but couldn't be unpacked (is a transfer still running?)".into()) }
}

/// Ok(Some(version)) when a new version was installed and needs a restart.
pub fn update_app() -> Result<Option<String>, String> {
    let (tag, body) = latest(REPO)?;
    if !newer(&tag, env!("CARGO_PKG_VERSION")) {
        return Ok(None);
    }
    let urls = asset_urls(&body);
    let url = urls.iter().find(|u| u.ends_with("/croc-transfer.exe")).ok_or("the new release has no Windows download")?;
    let sum_url = urls.iter().find(|u| u.ends_with("/croc-transfer.exe.sha256")).ok_or("the new release has no SHA-256 checksum, so it wasn't installed")?;
    let expected = expected_hash(&http_get(sum_url)?, "croc-transfer.exe").ok_or("couldn't read the release's SHA-256 checksum")?;
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let new = exe.with_extension("new");
    if let Err(e) = download(url, &new) {
        let _ = std::fs::remove_file(&new);
        return Err(e);
    }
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
    let out = run(Command::new(sys_tool("certutil")).arg("-hashfile").arg(path).arg("SHA256")).map_err(|e| format!("couldn't run certutil: {e}"))?;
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

pub fn start_menu_shortcut_path() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("APPDATA")?).join(r"Microsoft\Windows\Start Menu\Programs\Croc Transfer.lnk"))
}

/// Puts a "Croc Transfer" shortcut in the Start menu pointing at this exe, so Windows search and
/// "Recently added" find it. Rewritten when it's missing, when the exe has moved, or when `force` is set.
/// Ok(true) when it was (re)made.
pub fn ensure_start_menu_shortcut(force: bool) -> Result<bool, String> {
    if !cfg!(windows) {
        return Ok(false);
    }
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let lnk = start_menu_shortcut_path().ok_or("no APPDATA folder")?;
    let marker = bin_dir().with_file_name("shortcut.txt");
    let exe_s = exe.to_string_lossy().into_owned();
    if !force && lnk.exists() && std::fs::read_to_string(&marker).ok().as_deref() == Some(exe_s.as_str()) {
        return Ok(false);
    }
    write_shortcut(&lnk, &exe)?;
    let _ = std::fs::create_dir_all(marker.parent().unwrap());
    let _ = std::fs::write(&marker, exe_s);
    Ok(true)
}

/// Writes a .lnk with Windows' own shell API (no PowerShell, which antivirus or policies may block).
#[cfg(windows)]
fn write_shortcut(lnk: &std::path::Path, exe: &std::path::Path) -> Result<(), String> {
    use windows::core::{Interface, HSTRING};
    use windows::Win32::System::Com::*;
    use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};
    let err = |e: windows::core::Error| format!("couldn't add the Start menu shortcut: {}", e.message());
    if let Some(dir) = lnk.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED); // fine if this thread already has COM
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).map_err(err)?;
        link.SetPath(&HSTRING::from(exe.as_os_str())).map_err(err)?;
        link.SetWorkingDirectory(&HSTRING::from(exe.parent().unwrap_or(exe).as_os_str())).map_err(err)?;
        link.SetDescription(&HSTRING::from("Send and receive files with croc")).map_err(err)?;
        link.SetIconLocation(&HSTRING::from(exe.as_os_str()), 0).map_err(err)?;
        link.cast::<IPersistFile>().map_err(err)?.Save(&HSTRING::from(lnk.as_os_str()), true).map_err(err)?;
    }
    if lnk.exists() { Ok(()) } else { Err("couldn't add the Start menu shortcut".into()) }
}

#[cfg(not(windows))]
fn write_shortcut(_lnk: &std::path::Path, _exe: &std::path::Path) -> Result<(), String> {
    Ok(())
}

pub fn cleanup_old() {
    if let Ok(exe) = std::env::current_exe() {
        let _ = std::fs::remove_file(exe.with_extension("old"));
    }
}

/// Ties a helper (curl, croc, tar, certutil, powershell) to the app: it goes into a Windows job object
/// that Windows ends when the app exits, crashes or is killed, so nothing keeps downloading in the background.
/// Only helpers go in; browsers, Explorer windows and a restarted app are never attached and stay open.
#[cfg(windows)]
pub fn attach(child: &std::process::Child) {
    use std::os::windows::io::AsRawHandle;
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::System::JobObjects::*;
    static JOB: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    let job = *JOB.get_or_init(|| unsafe {
        let Ok(job) = CreateJobObjectW(None, None) else { return 0 };
        let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        let size = std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32;
        if SetInformationJobObject(job, JobObjectExtendedLimitInformation, &info as *const _ as *const std::ffi::c_void, size).is_err() {
            return 0;
        }
        // never closed on purpose: Windows closes it when the app exits, and that ends the helpers
        job.0 as usize
    });
    if job != 0 {
        unsafe {
            let _ = AssignProcessToJobObject(HANDLE(job as *mut _), HANDLE(child.as_raw_handle()));
        }
    }
}

#[cfg(not(windows))]
pub fn attach(_child: &std::process::Child) {} // shortcut: helpers outlive a crash elsewhere, add process groups if this ships there

/// Runs a helper to the end, tied to the app (see `attach`), and collects its output.
fn run(cmd: &mut Command) -> std::io::Result<std::process::Output> {
    use std::process::Stdio;
    let child = quiet(cmd).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn()?;
    attach(&child);
    child.wait_with_output()
}

/// Clears what older versions or a crash left behind: stuck downloads of ours whose app is gone,
/// and half-finished download files more than 10 minutes old.
pub fn cleanup_stale_downloads() {
    #[cfg(windows)]
    {
        // only curl processes downloading into our folder whose parent (an old copy of the app) no longer runs
        let script = "$all = Get-CimInstance Win32_Process; $ids = $all.ProcessId; \
                      $all | Where-Object { $_.Name -eq 'curl.exe' -and $_.CommandLine -like '*CrocTransfer*' -and $ids -notcontains $_.ParentProcessId } | \
                      ForEach-Object { Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue }";
        let _ = run(Command::new(sys_tool("WindowsPowerShell\\v1.0\\powershell")).args(["-NoProfile", "-NonInteractive", "-Command", script]));
    }
    let stale = |p: &std::path::Path| {
        std::fs::metadata(p).and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|age| age.as_secs() > 600)
    };
    let mut leftovers = vec![bin_dir().join("croc.zip")]; // the fixed name older versions used
    if let Ok(rd) = std::fs::read_dir(bin_dir()) {
        leftovers.extend(rd.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "part")));
    }
    if let Ok(exe) = std::env::current_exe() {
        leftovers.push(exe.with_extension("new"));
    }
    for p in leftovers {
        if stale(&p) {
            let _ = std::fs::remove_file(&p);
        }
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

    // Prints two process ids, then exits: the first (an attached helper) must be gone afterwards, the second (not attached) must survive.
    // Run: cargo test job_ends_helpers -- --ignored --nocapture, then look the ids up with tasklist.
    #[cfg(windows)]
    #[test]
    #[ignore]
    fn job_ends_helpers() {
        let ping = |n: &str| Command::new(sys_tool("PING")).args(["-n", n, "127.0.0.1"]).stdout(std::process::Stdio::null()).spawn().unwrap();
        let helper = ping("30");
        attach(&helper);
        let kept = ping("8");
        println!("HELPER={} KEPT={}", helper.id(), kept.id());
    }
    #[cfg(windows)]
    #[test]
    fn writes_shortcut() {
        let lnk = std::env::temp_dir().join("croc-transfer-test.lnk");
        let _ = std::fs::remove_file(&lnk);
        let exe = std::env::current_exe().unwrap();
        write_shortcut(&lnk, &exe).unwrap();
        // the .lnk stores the target's file name in UTF-16
        let bytes = std::fs::read(&lnk).unwrap();
        let name: Vec<u8> = exe.file_name().unwrap().to_string_lossy().encode_utf16().flat_map(|c| c.to_le_bytes()).collect();
        assert!(bytes.windows(name.len()).any(|w| w == name.as_slice()));
        let _ = std::fs::remove_file(&lnk);
    }

    // talks to GitHub: cargo test -- --ignored
    #[test]
    #[ignore]
    fn live_update_check() {
        let t = std::time::Instant::now();
        println!("app newer: {:?}", app_newer());
        println!("croc newer: {:?} (have {:?})", croc_newer(), croc_version());
        assert!(t.elapsed().as_secs() < 60);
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
