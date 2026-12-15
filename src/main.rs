#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
mod setup;
mod thumbs;

use eframe::egui;
use std::collections::HashSet;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

fn main() -> eframe::Result {
    setup::cleanup_old();
    let args: Vec<String> = std::env::args().collect();
    let shot = args.iter().position(|a| a == "--screenshot").and_then(|i| args.get(i + 1)).map(PathBuf::from);
    let mut viewport = egui::ViewportBuilder::default()
        .with_title("Croc Transfer")
        .with_inner_size([1000.0, 700.0])
        .with_min_inner_size([680.0, 460.0]);
    if shot.is_some() {
        viewport = viewport.with_active(false);
        #[cfg(windows)]
        {
            viewport = viewport.with_window_level(egui::WindowLevel::AlwaysOnBottom);
        }
    }
    #[allow(unused_mut)]
    let mut options = eframe::NativeOptions { viewport, ..Default::default() };
    #[cfg(target_os = "macos")]
    if shot.is_some() {
        options.event_loop_builder = Some(Box::new(|b| {
            use winit::platform::macos::EventLoopBuilderExtMacOS;
            b.with_activate_ignoring_other_apps(false);
        }));
    }
    // --tab receive|send opens on that page (handy for screenshots)
    let start = args.iter().position(|a| a == "--tab").and_then(|i| args.get(i + 1)).cloned();
    eframe::run_native(
        "Croc Transfer",
        options,
        Box::new(move |cc| {
            let mut app = App::new(&cc.egui_ctx, shot);
            match start.as_deref() {
                Some("receive") => app.tab = Tab::Receive,
                Some("send") => app.tab = Tab::Send,
                Some("system") => app.tab = Tab::System,
                _ => {}
            }
            Ok(Box::new(app))
        }),
    )
}

// ---------- data ----------

#[derive(PartialEq, Clone, Copy)]
enum Tab {
    Dashboard,
    Receive,
    Send,
    System,
}

#[derive(PartialEq, Clone, Copy)]
enum SortBy {
    Date,
    Name,
    Size,
    Type,
}

struct Entry {
    path: PathBuf,
    name: String,
    is_dir: bool,
    size: u64,
    modified: SystemTime,
}

#[derive(Default, Clone, PartialEq)]
enum Status {
    #[default]
    Waiting,
    Running,
    Done,
    Failed(String),
    Cancelled,
}

#[derive(Default)]
struct Progress {
    percent: f32,
    file: String,
    status: Status,
    last_line: String,
    results: Vec<PathBuf>,
}

struct Transfer {
    sending: bool,
    code: String,
    label: String,
    prog: Arc<Mutex<Progress>>,
    child: Arc<Mutex<Option<Child>>>,
    recorded: bool,
}

struct Recent {
    when: u64,
    code: String,
    path: PathBuf,
}

#[derive(Default)]
struct SetupState {
    croc: String,          // empty = ready
    croc_ver: String,      // installed croc version, shown on every page
    update: String,        // message from the last update check
    restart: bool,         // a new version is in place
    busy: bool,
    app_avail: String,     // newer app version found by the last check
    up_to_date: bool,      // the last check found no newer app
    croc_avail: String,    // newer croc version found by the last check
    croc_busy: bool,       // a croc check or update is running
    croc_status: String,   // message from the last croc check/update, shown on the System page
    shortcut: String,      // Start menu shortcut status, shown on the System page
}

fn shortcut_message(r: Result<bool, String>) -> String {
    match r {
        Ok(true) => "Added ✔ (search \"Croc\" in Start)".into(),
        Ok(false) if setup::start_menu_shortcut_path().is_some_and(|p| p.exists()) => "In the Start menu ✔".into(),
        Ok(false) => "Not added".into(),
        Err(e) => e,
    }
}

/// Looks for a newer app without installing anything.
fn check_app(setup: &Mutex<SetupState>) {
    let app = setup::app_newer();
    let mut s = setup.lock().unwrap();
    s.app_avail = app.clone().ok().flatten().unwrap_or_default();
    s.up_to_date = matches!(app, Ok(None));
    s.update = match app {
        Ok(None) => "Up to date.".into(),
        Ok(Some(v)) => format!("Version {v} is available."),
        Err(_) => "Couldn't check for updates (offline?).".into(),
    };
}

/// Looks for a newer croc without installing anything.
fn check_croc(setup: &Mutex<SetupState>) {
    let croc = setup::croc_newer();
    let mut s = setup.lock().unwrap();
    s.croc_avail = croc.clone().ok().flatten().unwrap_or_default();
    s.croc_status = match croc {
        Ok(None) => "croc is up to date.".into(),
        Ok(Some(v)) => format!("croc {v} is available."),
        Err(_) => "Couldn't check for croc updates (offline?).".into(),
    };
}

struct App {
    tab: Tab,
    shot: Option<PathBuf>,
    frames: u32,
    code_in: String,
    dest: String,
    save_as: String,
    picked_file: Option<PathBuf>,
    root: Option<PathBuf>,
    cwd: Option<PathBuf>,
    entries: Vec<Entry>,
    selected: HashSet<PathBuf>,
    sort: SortBy,
    desc: bool,
    grid: bool,
    transfers: Vec<Transfer>,
    recent_down: Vec<Recent>,
    recent_up: Vec<Recent>,
    thumbs: thumbs::Thumbs,
    setup: Arc<Mutex<SetupState>>,
}

impl App {
    fn new(ctx: &egui::Context, shot: Option<PathBuf>) -> Self {
        let mut style = (*ctx.global_style()).clone();
        style.spacing.item_spacing = egui::vec2(8.0, 6.0);
        style.spacing.button_padding = egui::vec2(12.0, 6.0);
        let v = &mut style.visuals;
        v.panel_fill = PAGE;
        v.extreme_bg_color = egui::Color32::from_rgb(20, 19, 18);
        v.faint_bg_color = SURFACE;
        v.selection.bg_fill = ACCENT.gamma_multiply(0.7);
        v.hyperlink_color = ACCENT;
        for w in [&mut v.widgets.inactive, &mut v.widgets.hovered, &mut v.widgets.active, &mut v.widgets.noninteractive] {
            w.corner_radius = 8.into();
        }
        v.widgets.inactive.weak_bg_fill = SURFACE;
        v.widgets.inactive.bg_fill = SURFACE;
        v.widgets.hovered.weak_bg_fill = egui::Color32::from_rgb(58, 54, 50);
        v.widgets.noninteractive.bg_stroke.color = egui::Color32::from_rgb(56, 52, 48);
        v.override_text_color = Some(TEXT);
        v.weak_text_color = Some(MUTED);
        use egui::{FontId, TextStyle};
        style.text_styles = [
            (TextStyle::Heading, FontId::proportional(24.0)),
            (TextStyle::Body, FontId::proportional(16.0)),
            (TextStyle::Button, FontId::proportional(16.0)),
            (TextStyle::Monospace, FontId::monospace(15.0)),
            (TextStyle::Small, FontId::proportional(13.0)),
        ]
        .into();
        ctx.set_global_style(style);
        let home = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")).map(PathBuf::from).unwrap_or_default();
        // busy until the launch check reports, so nothing flashes "not installed" in the meantime
        let setup = Arc::new(Mutex::new(SetupState { busy: shot.is_none(), croc_busy: shot.is_none(), ..Default::default() }));
        if shot.is_none() {
            ensure_croc(setup.clone(), ctx.clone());
        } else {
            // screenshots skip the network check but still show the real croc version
            setup.lock().unwrap().croc_ver = setup::croc_version().unwrap_or_default();
        }
        Self {
            tab: Tab::Dashboard,
            shot,
            frames: 0,
            code_in: String::new(),
            dest: home.join("Downloads").to_string_lossy().into_owned(),
            save_as: String::new(),
            picked_file: None,
            root: None,
            cwd: None,
            entries: Vec::new(),
            selected: HashSet::new(),
            sort: SortBy::Date,
            desc: true,
            grid: false,
            transfers: Vec::new(),
            recent_down: load_recent("downloads"),
            recent_up: load_recent("uploads"),
            thumbs: thumbs::Thumbs::new(ctx),
            setup,
        }
    }

    fn open_folder(&mut self, dir: PathBuf) {
        self.entries = std::fs::read_dir(&dir)
            .map(|rd| {
                rd.flatten()
                    .filter_map(|e| {
                        let md = e.metadata().ok()?;
                        Some(Entry {
                            name: e.file_name().to_string_lossy().into_owned(),
                            path: e.path(),
                            is_dir: md.is_dir(),
                            size: md.len(),
                            modified: md.modified().unwrap_or(UNIX_EPOCH),
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();
        self.cwd = Some(dir);
        self.sort_entries();
    }

    fn sort_entries(&mut self) {
        let (sort, desc) = (self.sort, self.desc);
        self.entries.sort_by(|a, b| {
            let o = match sort {
                SortBy::Date => a.modified.cmp(&b.modified),
                SortBy::Name => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
                SortBy::Size => a.size.cmp(&b.size),
                SortBy::Type => ext(&a.path).cmp(&ext(&b.path)),
            };
            // folders stay on top, like Explorer
            b.is_dir.cmp(&a.is_dir).then(if desc { o.reverse() } else { o })
        });
    }

    fn start_send(&mut self, ctx: &egui::Context, paths: Vec<PathBuf>) {
        if paths.is_empty() {
            return;
        }
        let code = make_code();
        let mut cmd = Command::new(setup::croc_path());
        cmd.args(["send", "--code", &code]).args(&paths);
        let label = if paths.len() == 1 { file_name(&paths[0]) } else { format!("{} items", paths.len()) };
        let t = Transfer { sending: true, code, label, prog: Default::default(), child: Default::default(), recorded: false };
        run_croc(cmd, t.prog.clone(), t.child.clone(), ctx.clone(), move || Ok(paths));
        self.transfers.insert(0, t);
    }

    fn start_receive(&mut self, ctx: &egui::Context) {
        let code = clean_code(&self.code_in);
        let dest = PathBuf::from(self.dest.trim());
        let save_as = self.save_as.trim().to_string();
        let _ = std::fs::create_dir_all(&dest);
        let before: HashSet<_> = std::fs::read_dir(&dest).map(|r| r.flatten().map(|e| e.file_name()).collect()).unwrap_or_default();
        let started = SystemTime::now() - Duration::from_secs(2);
        let mut cmd = Command::new(setup::croc_path());
        // CROC_SECRET keeps the code off the command line where other programs could read it
        cmd.env("CROC_SECRET", &code).args(["--yes", "--rename", "--out"]).arg(&dest);
        let t = Transfer { sending: false, code: code.clone(), label: format!("Code {code}"), prog: Default::default(), child: Default::default(), recorded: false };
        run_croc(cmd, t.prog.clone(), t.child.clone(), ctx.clone(), move || {
            let mut got: Vec<PathBuf> = std::fs::read_dir(&dest)
                .map(|r| {
                    r.flatten()
                        .filter(|e| !before.contains(&e.file_name()) || e.metadata().and_then(|m| m.modified()).map(|m| m >= started).unwrap_or(false))
                        .map(|e| e.path())
                        .collect()
                })
                .unwrap_or_default();
            if !save_as.is_empty() && got.len() == 1 {
                let mut name = save_as.clone();
                if Path::new(&name).extension().is_none() && !got[0].is_dir() {
                    if let Some(e) = got[0].extension() {
                        name = format!("{name}.{}", e.to_string_lossy());
                    }
                }
                let target = dest.join(&name);
                if target.exists() {
                    return Err(format!("Received, but \"{name}\" already exists, so it kept the name {}", file_name(&got[0])));
                }
                std::fs::rename(&got[0], &target).map_err(|e| format!("Received, but couldn't rename it: {e}"))?;
                got[0] = target;
            }
            Ok(got)
        });
        self.transfers.insert(0, t);
        self.code_in.clear();
        self.save_as.clear();
    }
}

fn ensure_croc(setup: Arc<Mutex<SetupState>>, ctx: egui::Context) {
    std::thread::spawn(move || {
        setup::cleanup_stale_downloads();
        let r = setup::ensure_start_menu_shortcut(false);
        setup.lock().unwrap().shortcut = shortcut_message(r);
        if let Some(v) = setup::croc_version() {
            setup.lock().unwrap().croc_ver = v;
        } else {
            setup.lock().unwrap().croc = "croc isn't installed yet, downloading it…".into();
            ctx.request_repaint();
            let msg = match setup::update_croc() {
                Ok(_) => String::new(),
                Err(e) => format!("Couldn't get croc: {e}"),
            };
            let mut s = setup.lock().unwrap();
            s.croc = msg;
            s.croc_ver = setup::croc_version().unwrap_or_default();
        }
        ctx.request_repaint();
        // the automatic check at launch: only looks; the Update card and the System page install
        setup.lock().unwrap().croc_busy = true;
        check_croc(&setup);
        check_app(&setup);
        let mut s = setup.lock().unwrap();
        s.busy = false;
        s.croc_busy = false;
        drop(s);
        ctx.request_repaint();
    });
}

// ---------- croc process ----------

fn run_croc(
    mut cmd: Command,
    prog: Arc<Mutex<Progress>>,
    slot: Arc<Mutex<Option<Child>>>,
    ctx: egui::Context,
    after: impl FnOnce() -> Result<Vec<PathBuf>, String> + Send + 'static,
) {
    cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    setup::quiet(&mut cmd);
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            prog.lock().unwrap().status = Status::Failed(format!("Couldn't start croc ({e}). Open System to install it."));
            return;
        }
    };
    setup::attach(&child); // closing the app ends this transfer instead of leaving croc running unseen
    let out = child.stdout.take().unwrap();
    let err = child.stderr.take().unwrap();
    *slot.lock().unwrap() = Some(child);
    let (p2, c2) = (prog.clone(), ctx.clone());
    let t_out = std::thread::spawn(move || pump(out, &p2, &c2));
    std::thread::spawn(move || {
        pump(err, &prog, &ctx);
        let _ = t_out.join();
        let ok = slot.lock().unwrap().take().and_then(|mut c| c.wait().ok()).map(|s| s.success()).unwrap_or(false);
        if prog.lock().unwrap().status == Status::Cancelled {
            return;
        }
        let res = if ok { after() } else { Err(String::new()) };
        let mut p = prog.lock().unwrap();
        match res {
            Ok(r) => {
                p.results = r;
                p.percent = 1.0;
                p.status = Status::Done;
            }
            Err(e) => {
                let e = if e.is_empty() { if p.last_line.is_empty() { "croc stopped".into() } else { p.last_line.clone() } } else { e };
                p.status = Status::Failed(e);
            }
        }
        ctx.request_repaint();
    });
}

fn pump(mut r: impl Read, prog: &Mutex<Progress>, ctx: &egui::Context) {
    let mut buf = [0u8; 4096];
    let mut line = Vec::new();
    while let Ok(n) = r.read(&mut buf) {
        if n == 0 {
            break;
        }
        for &b in &buf[..n] {
            if b == b'\r' || b == b'\n' {
                apply_line(&String::from_utf8_lossy(&line), prog);
                line.clear();
            } else {
                line.push(b);
            }
        }
        ctx.request_repaint();
    }
    apply_line(&String::from_utf8_lossy(&line), prog);
}

/// croc's progress bar looks like `movie.mp4  45% |████      | (1.2/2.6 GB, 30 MB/s)`.
fn parse_progress(s: &str) -> Option<(String, f32)> {
    let pct = s.find('%')?;
    if !s[pct..].contains('|') {
        return None;
    }
    let start = s[..pct].rfind(|c: char| !c.is_ascii_digit() && c != '.').map(|i| i + 1).unwrap_or(0);
    let v: f32 = s[start..pct].parse().ok()?;
    Some((s[..start].trim().to_string(), v / 100.0))
}

fn apply_line(raw: &str, prog: &Mutex<Progress>) {
    let s = strip_ansi(raw);
    let s = s.trim();
    if s.is_empty() {
        return;
    }
    let mut p = prog.lock().unwrap();
    if let Some((file, v)) = parse_progress(s) {
        p.percent = v;
        if !file.is_empty() {
            p.file = file;
        }
        if p.status == Status::Waiting {
            p.status = Status::Running;
        }
    } else {
        p.last_line = s.to_string();
    }
}

/// The code out of whatever was pasted: a bare code, a croc link (`https://getcroc.com/?code=...`)
/// or a croc command (`croc 1234-a-b-c`, `CROC_SECRET="1234-a-b-c" croc`, `set CROC_SECRET=...`).
fn clean_code(input: &str) -> String {
    let s = input.trim();
    if let Some(i) = s.find("code=") {
        let v = &s[i + 5..];
        let v = &v[..v.find(['&', '#', ' ', '"', '\'']).unwrap_or(v.len())];
        return percent_decode(v);
    }
    if s.starts_with("http") {
        return s.to_string(); // shortcut: other link shapes go to croc untouched, add them here if croc prints new ones
    }
    s.split([' ', '&'])
        .map(|t| t.trim_start_matches("CROC_SECRET=").trim_matches(['"', '\'']))
        .find(|t| !t.is_empty() && !["croc", "set", "export"].contains(&t.to_lowercase().as_str()) && !t.starts_with('-'))
        .unwrap_or("")
        .to_string()
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        let hex = |c: u8| (c as char).to_digit(16);
        match (b[i], b.get(i + 1).and_then(|&c| hex(c)), b.get(i + 2).and_then(|&c| hex(c))) {
            (b'%', Some(h), Some(l)) => {
                out.push((h * 16 + l) as u8);
                i += 3;
            }
            (b'+', _, _) => {
                out.push(b' ');
                i += 1;
            }
            (c, _, _) => {
                out.push(c);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn strip_ansi(s: &str) -> String {
    let mut out = String::new();
    let mut esc = false;
    for c in s.chars() {
        if c == '\x1b' {
            esc = true;
        } else if esc {
            if c.is_ascii_alphabetic() {
                esc = false;
            }
        } else {
            out.push(c);
        }
    }
    out
}

// ---------- helpers ----------

fn make_code() -> String {
    const WORDS: [&str; 32] = [
        "apple", "river", "comet", "tiger", "maple", "ocean", "piano", "rocket", "cactus", "falcon", "harbor", "lemon", "meadow", "nebula", "orbit", "pepper",
        "quartz", "raven", "saddle", "tundra", "velvet", "willow", "zephyr", "amber", "bison", "cobalt", "dune", "ember", "fjord", "glacier", "hazel", "igloo",
    ];
    let mut x = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos() as u64 ^ std::process::id() as u64;
    let mut next = || {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        x
    };
    // shortcut: time-seeded words, not a crypto RNG; croc's PAKE still protects the transfer
    format!("{:04}-{}-{}-{}", next() % 10000, WORDS[(next() % 32) as usize], WORDS[(next() % 32) as usize], WORDS[(next() % 32) as usize])
}

fn file_name(p: &Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| p.to_string_lossy().into_owned())
}

fn ext(p: &Path) -> String {
    p.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default()
}

fn fmt_size(b: u64) -> String {
    let units = ["B", "KB", "MB", "GB", "TB"];
    let mut v = b as f64;
    let mut i = 0;
    while v >= 1024.0 && i < units.len() - 1 {
        v /= 1024.0;
        i += 1;
    }
    if i == 0 { format!("{b} B") } else { format!("{v:.1} {}", units[i]) }
}

fn local_offset_secs() -> i64 {
    #[cfg(windows)]
    unsafe {
        use windows::Win32::System::Time::*;
        let mut tz = TIME_ZONE_INFORMATION::default();
        let r = GetTimeZoneInformation(&mut tz);
        // shortcut: uses today's daylight-saving state for every date
        let bias = tz.Bias + if r == 2 { tz.DaylightBias } else { tz.StandardBias };
        return -(bias as i64) * 60;
    }
    #[allow(unreachable_code)]
    0
}

fn fmt_time(t: SystemTime) -> String {
    let secs = t.duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0) + local_offset_secs();
    let (days, rem) = (secs.div_euclid(86400), secs.rem_euclid(86400));
    // civil-from-days (Howard Hinnant)
    let z = days + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + if m <= 2 { 1 } else { 0 };
    format!("{y}-{m:02}-{d:02} {:02}:{:02}", rem / 3600, rem % 3600 / 60)
}

fn ago(when: u64) -> String {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs();
    let s = now.saturating_sub(when);
    match s {
        0..=59 => "just now".into(),
        60..=3599 => format!("{} min ago", s / 60),
        3600..=86399 => format!("{} h ago", s / 3600),
        _ => fmt_time(UNIX_EPOCH + Duration::from_secs(when)),
    }
}

fn show_in_explorer(p: &Path) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let _ = Command::new("explorer").raw_arg(format!("/select,\"{}\"", p.display())).spawn();
    }
    #[cfg(target_os = "macos")]
    let _ = Command::new("open").arg("-R").arg(p).spawn();
    #[cfg(all(unix, not(target_os = "macos")))]
    let _ = Command::new("xdg-open").arg(p.parent().unwrap_or(p)).spawn();
}

fn recent_file(kind: &str) -> PathBuf {
    let base = std::env::var_os("APPDATA").or_else(|| std::env::var_os("HOME")).map(PathBuf::from).unwrap_or_default();
    base.join("CrocTransfer").join(format!("recent_{kind}.txt"))
}

fn load_recent(kind: &str) -> Vec<Recent> {
    std::fs::read_to_string(recent_file(kind))
        .unwrap_or_default()
        .lines()
        .filter_map(|l| {
            let mut it = l.splitn(3, '\t');
            Some(Recent { when: it.next()?.parse().ok()?, code: it.next()?.to_string(), path: PathBuf::from(it.next()?) })
        })
        .collect()
}

fn save_recent(kind: &str, list: &[Recent]) {
    let f = recent_file(kind);
    let _ = std::fs::create_dir_all(f.parent().unwrap());
    let text: String = list.iter().map(|r| format!("{}\t{}\t{}\n", r.when, r.code, r.path.display())).collect();
    let _ = std::fs::write(f, text);
}

// One burnt-orange accent on warm charcoal; dark text on anything orange.
const ACCENT: egui::Color32 = egui::Color32::from_rgb(232, 112, 26);
const ON_ACCENT: egui::Color32 = egui::Color32::from_rgb(28, 16, 8);
const GOOD: egui::Color32 = egui::Color32::from_rgb(76, 190, 110);
const WARN: egui::Color32 = egui::Color32::from_rgb(236, 172, 48);
const BAD: egui::Color32 = egui::Color32::from_rgb(240, 96, 80);
const SIDEBAR: egui::Color32 = egui::Color32::from_rgb(18, 17, 16);
const PAGE: egui::Color32 = egui::Color32::from_rgb(28, 26, 24);
const SURFACE: egui::Color32 = egui::Color32::from_rgb(42, 39, 36);
const TEXT: egui::Color32 = egui::Color32::from_rgb(236, 232, 226);
const MUTED: egui::Color32 = egui::Color32::from_rgb(178, 170, 160);
const DASH_C: egui::Color32 = egui::Color32::from_rgb(236, 172, 48);
const RECV_C: egui::Color32 = ACCENT;
const SEND_C: egui::Color32 = egui::Color32::from_rgb(244, 150, 60);
const DISCORD: egui::Color32 = egui::Color32::from_rgb(88, 101, 242);
const DISCORD_URL: &str = "https://discord.gg/HJUDk6r2KB";
const KOFI: egui::Color32 = egui::Color32::from_rgb(114, 165, 242);
const KOFI_URL: &str = "https://ko-fi.com/whoathatsdak";

fn draw_thumb(ui: &mut egui::Ui, tex: Option<egui::TextureHandle>, size: f32, is_dir: bool) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(size, size), egui::Sense::click());
    if let Some(t) = tex {
        let [w, h] = t.resolution();
        let s = size / w.max(h) as f32;
        let r = egui::Rect::from_center_size(rect.center(), egui::vec2(w as f32 * s, h as f32 * s));
        ui.painter().image(t.id(), r, egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), egui::Color32::WHITE);
    } else {
        ui.painter().rect_filled(rect, 4.0, ui.visuals().faint_bg_color);
        let icon = if is_dir { "📁" } else { "📄" };
        ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, icon, egui::FontId::proportional(size * 0.45), ui.visuals().weak_text_color());
    }
    resp
}

fn section(ui: &mut egui::Ui, title: &str) {
    ui.add_space(14.0);
    ui.horizontal(|ui| {
        let (r, _) = ui.allocate_exact_size(egui::vec2(4.0, 14.0), egui::Sense::hover());
        ui.painter().rect_filled(r, 2.0, ACCENT);
        ui.label(egui::RichText::new(title.to_uppercase()).strong().size(13.0).extra_letter_spacing(1.5).color(MUTED));
    });
    ui.separator();
}

// ---------- UI ----------

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        // Grow everything with the window: the layout is designed for ~1100 points wide.
        // Based on physical pixels so changing the zoom can't feed back into itself.
        let phys_w = ctx.content_rect().width() * ctx.pixels_per_point();
        let native = ctx.native_pixels_per_point().unwrap_or(1.0);
        let zoom = (phys_w / (native * 1100.0)).clamp(1.0, 2.5);
        if (zoom - ctx.zoom_factor()).abs() > 0.02 {
            ctx.set_zoom_factor(zoom);
        }
        if let Some(path) = &self.shot {
            self.frames += 1;
            ctx.request_repaint();
            if self.frames == 120 {
                let path = path.clone();
                ctx.request_screenshot(move |img| {
                    let px: Vec<u8> = img.pixels().iter().flat_map(|c| c.to_array()).collect();
                    if let Some(d) = path.parent() {
                        let _ = std::fs::create_dir_all(d);
                    }
                    let _ = image::save_buffer(&path, &px, img.resolution()[0] as u32, img.resolution()[1] as u32, image::ExtendedColorType::Rgba8);
                    std::process::exit(0);
                });
            }
        }

        // Record finished transfers into the recent lists.
        for t in &mut self.transfers {
            let p = t.prog.lock().unwrap();
            if p.status == Status::Done && !t.recorded {
                t.recorded = true;
                let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs();
                let (list, kind) = if t.sending { (&mut self.recent_up, "uploads") } else { (&mut self.recent_down, "downloads") };
                for path in &p.results {
                    list.insert(0, Recent { when: now, code: t.code.clone(), path: path.clone() });
                }
                list.truncate(50);
                save_recent(kind, list);
            }
        }
        if self.transfers.iter().any(|t| matches!(t.prog.lock().unwrap().status, Status::Waiting | Status::Running)) {
            ctx.request_repaint_after(Duration::from_millis(200));
        }

        let st = self.setup.lock().unwrap();
        let (busy, restart, update_msg, croc_msg, croc_ver) = (st.busy, st.restart, st.update.clone(), st.croc.clone(), st.croc_ver.clone());
        let (app_avail, croc_avail, up_to_date) = (st.app_avail.clone(), st.croc_avail.clone(), st.up_to_date);
        let croc_busy = st.croc_busy;
        drop(st);

        egui::Panel::left("nav")
            .exact_size(250.0)
            .resizable(false)
            .frame(egui::Frame::new().fill(SIDEBAR).inner_margin(egui::Margin::symmetric(16, 22)))
            .show(ui, |ui| {
                // wordmark + badge
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    ui.label(egui::RichText::new("CROC").size(28.0).strong().italics().color(ACCENT));
                    ui.label(egui::RichText::new("TRANSFER").size(28.0).strong().italics().color(TEXT));
                });
                egui::Frame::new().fill(ACCENT).corner_radius(4).inner_margin(egui::Margin::symmetric(7, 2)).show(ui, |ui| {
                    ui.label(egui::RichText::new("BY WHOATHATSDAK").size(11.0).strong().color(ON_ACCENT));
                });
                ui.add_space(26.0);
                for (tab, icon, text, color) in [
                    (Tab::Dashboard, "◆", "Dashboard", DASH_C),
                    (Tab::Receive, "↓", "Receive", RECV_C),
                    (Tab::Send, "↑", "Send", SEND_C),
                    (Tab::System, "⚙", "System", MUTED),
                ] {
                    let r = nav_item(ui, self.tab == tab, icon, text, color);
                    // badge when croc has an update waiting, like VODKA's System "1"
                    if tab == Tab::System && (!croc_avail.is_empty() || !croc_msg.is_empty()) {
                        let c = r.rect.right_center() - egui::vec2(22.0, 0.0);
                        ui.painter().circle_filled(c, 10.0, ACCENT);
                        ui.painter().text(c, egui::Align2::CENTER_CENTER, "1", egui::FontId::proportional(13.0), ON_ACCENT);
                    }
                    if r.clicked() {
                        self.tab = tab;
                    }
                }

                ui.with_layout(egui::Layout::bottom_up(egui::Align::Min), |ui| {
                    let (label, right) = if restart {
                        ("Update ready".to_string(), "Restart".to_string())
                    } else {
                        let right = if busy {
                            "Checking…".to_string()
                        } else if !app_avail.is_empty() {
                            format!("Update {app_avail}")
                        } else if up_to_date {
                            "Up to date ✔".into()
                        } else {
                            "Update".into()
                        };
                        (format!("v{}", env!("CARGO_PKG_VERSION")), right)
                    };
                    // orange only when there's something to do, like VODKA's update card
                    let action = restart || !app_avail.is_empty() || !up_to_date;
                    let (fill, fg) = if action { (ACCENT, ON_ACCENT) } else { (SURFACE, TEXT) };
                    let up = card(ui, fill, fg, "", &label, &right).on_hover_text("Check for and install the newest version of this app (croc updates are on the System page)");
                    if up.clicked() && !busy {
                        if restart {
                            if let Ok(exe) = std::env::current_exe() {
                                let _ = Command::new(exe).spawn();
                                std::process::exit(0);
                            }
                        } else {
                            self.start_update(&ctx);
                        }
                    }
                    if !update_msg.is_empty() {
                        ui.add(egui::Label::new(egui::RichText::new(&update_msg).size(12.0).color(MUTED)).wrap());
                    }
                    ui.add_space(8.0);
                    if card(ui, KOFI, ON_ACCENT, "♥", "Support Croc Transfer\nBuy me a Ko-fi", "").clicked() {
                        ui.ctx().open_url(egui::OpenUrl::new_tab(KOFI_URL));
                    }
                    if card(ui, DISCORD, egui::Color32::WHITE, "💬", "Join our Discord\nCroc Transfer community", "").clicked() {
                        ui.ctx().open_url(egui::OpenUrl::new_tab(DISCORD_URL));
                    }
                });
            });

        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(PAGE).inner_margin(egui::Margin { left: 40, right: 32, top: 30, bottom: 16 }))
            .show(ui, |ui| {
                egui::ScrollArea::vertical().id_salt("page").auto_shrink([false, false]).show(ui, |ui| {
                    ui.set_max_width(ui.available_width().min(900.0));
                    let (title, sub) = match self.tab {
                        Tab::Dashboard => ("Dashboard", "Everything at a glance: what's moving, what came in and what went out."),
                        Tab::Receive => ("Receive", "Type the code someone gave you, pick where it goes, and it downloads."),
                        Tab::Send => ("Send", "Pick a file or a folder, then share the code with whoever should get it."),
                        Tab::System => ("System", "croc, the program doing the transfers behind the scenes, and this app's version."),
                    };
                    ui.label(egui::RichText::new(title).size(34.0).strong().color(TEXT));
                    ui.label(egui::RichText::new(sub).color(MUTED));
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        if croc_msg.is_empty() {
                            dot(ui, GOOD, &if croc_ver.is_empty() { "croc ready".to_string() } else { format!("croc {croc_ver} ready") });
                        } else {
                            dot(ui, WARN, &croc_msg);
                        }
                        let active = self.transfers.iter().filter(|t| matches!(t.prog.lock().unwrap().status, Status::Waiting | Status::Running)).count();
                        dot(ui, if active > 0 { ACCENT } else { MUTED }, &format!("{active} active transfer{}", if active == 1 { "" } else { "s" }));
                        if !croc_avail.is_empty() && !croc_busy && self.tab != Tab::System {
                            dot(ui, WARN, &format!("croc {croc_avail} available (see System)"));
                        }
                        if restart {
                            dot(ui, ACCENT, "Update ready, restart to finish");
                        }
                    });
                    ui.add_space(14.0);
                    match self.tab {
                        Tab::Dashboard => self.dashboard_tab(ui, &ctx),
                        Tab::Receive => self.receive_tab(ui, &ctx),
                        Tab::Send => self.send_tab(ui, &ctx),
                        Tab::System => self.system_tab(ui, &ctx),
                    }
                });
            });
    }
}

fn nav_item(ui: &mut egui::Ui, selected: bool, icon: &str, text: &str, color: egui::Color32) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 46.0), egui::Sense::click());
    if selected || resp.hovered() {
        ui.painter().rect_filled(rect, 10.0, if selected { color.gamma_multiply(0.22) } else { SURFACE.gamma_multiply(0.6) });
    }
    if selected {
        ui.painter().rect_filled(egui::Rect::from_min_size(rect.left_top() + egui::vec2(0.0, 10.0), egui::vec2(4.0, 26.0)), 2.0, color);
    }
    // round colored chip behind the icon
    let chip = rect.left_center() + egui::vec2(28.0, 0.0);
    ui.painter().circle_filled(chip, 14.0, color.gamma_multiply(if selected { 1.0 } else { 0.35 }));
    ui.painter().text(chip, egui::Align2::CENTER_CENTER, icon, egui::FontId::proportional(15.0), if selected { egui::Color32::BLACK } else { TEXT });
    ui.painter().text(rect.left_center() + egui::vec2(54.0, 0.0), egui::Align2::LEFT_CENTER, text, egui::FontId::proportional(17.0), if selected { TEXT } else { MUTED });
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// A tinted tile with a big number, for the dashboard.
fn stat(ui: &mut egui::Ui, color: egui::Color32, icon: &str, value: &str, label: &str) {
    egui::Frame::new()
        .fill(color.gamma_multiply(0.16))
        .stroke((1.0, color.gamma_multiply(0.55)))
        .corner_radius(12)
        .inner_margin(14)
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.label(egui::RichText::new(icon).size(20.0).color(color));
            ui.label(egui::RichText::new(value).size(30.0).strong().color(color));
            ui.label(egui::RichText::new(label).color(TEXT));
        });
}

/// A filled sidebar card: icon, one or two lines on the left, optional text on the right.
fn card(ui: &mut egui::Ui, fill: egui::Color32, fg: egui::Color32, icon: &str, left: &str, right: &str) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 58.0), egui::Sense::click());
    let fill = if resp.hovered() { fill.gamma_multiply(1.15) } else { fill };
    ui.painter().rect_filled(rect, 8.0, fill);
    let mut x = rect.left() + 16.0;
    if !icon.is_empty() {
        ui.painter().text(egui::pos2(x + 8.0, rect.center().y), egui::Align2::CENTER_CENTER, icon, egui::FontId::proportional(20.0), fg);
        x += 34.0;
    }
    let mut lines = left.lines();
    if let (Some(a), Some(b)) = (lines.next(), lines.next()) {
        ui.painter().text(egui::pos2(x, rect.center().y - 9.0), egui::Align2::LEFT_CENTER, a, egui::FontId::proportional(16.0), fg);
        ui.painter().text(egui::pos2(x, rect.center().y + 10.0), egui::Align2::LEFT_CENTER, b, egui::FontId::proportional(13.0), fg.gamma_multiply(0.85));
    } else {
        ui.painter().text(egui::pos2(x, rect.center().y), egui::Align2::LEFT_CENTER, left, egui::FontId::proportional(16.0), fg);
    }
    if !right.is_empty() {
        ui.painter().text(rect.right_center() - egui::vec2(16.0, 0.0), egui::Align2::RIGHT_CENTER, right, egui::FontId::proportional(16.0), fg);
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

fn dot(ui: &mut egui::Ui, color: egui::Color32, text: &str) {
    let (r, _) = ui.allocate_exact_size(egui::vec2(10.0, 10.0), egui::Sense::hover());
    ui.painter().circle_filled(r.center(), 4.0, color);
    ui.label(egui::RichText::new(text).color(MUTED));
    ui.add_space(12.0);
}

impl App {
    fn start_update(&self, ctx: &egui::Context) {
        let (setup, c) = (self.setup.clone(), ctx.clone());
        {
            let mut s = setup.lock().unwrap();
            s.busy = true;
            s.update = "Checking for updates…".into();
        }
        std::thread::spawn(move || {
            let r = setup::update_app();
            let mut s = setup.lock().unwrap();
            s.busy = false;
            match r {
                Ok(Some(v)) => {
                    s.restart = true;
                    s.app_avail.clear();
                    s.update = format!("Version {v} downloaded.");
                }
                Ok(None) => {
                    s.app_avail.clear();
                    s.up_to_date = true;
                    s.update = "Up to date.".into();
                }
                Err(e) => s.update = format!("Update failed: {e}."),
            }
            c.request_repaint();
        });
    }

    /// System page: install the newest croc, or just look when `install` is false.
    fn start_croc(&self, ctx: &egui::Context, install: bool) {
        let (setup, c) = (self.setup.clone(), ctx.clone());
        {
            let mut s = setup.lock().unwrap();
            s.croc_busy = true;
            s.croc_status = if install { "Downloading croc…".into() } else { "Checking for croc updates…".into() };
        }
        std::thread::spawn(move || {
            if install {
                let r = setup::update_croc();
                let mut s = setup.lock().unwrap();
                s.croc_ver = setup::croc_version().unwrap_or_default();
                match r {
                    Ok(v) => {
                        s.croc.clear();
                        s.croc_avail.clear();
                        s.croc_status = v.map(|v| format!("croc updated to {v}.")).unwrap_or_else(|| "croc is up to date.".into());
                    }
                    Err(e) => s.croc_status = format!("Couldn't update croc: {e}"),
                }
            } else {
                check_croc(&setup);
            }
            setup.lock().unwrap().croc_busy = false;
            c.request_repaint();
        });
    }

    fn system_tab(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let s = self.setup.lock().unwrap();
        let (ver, avail, busy, status, problem) = (s.croc_ver.clone(), s.croc_avail.clone(), s.croc_busy, s.croc_status.clone(), s.croc.clone());
        let (app_msg, app_busy, shortcut) = (s.update.clone(), s.busy, s.shortcut.clone());
        drop(s);

        section(ui, "croc");
        egui::Frame::group(ui.style()).inner_margin(12.0).show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            egui::Grid::new("croc_info").num_columns(2).spacing([16.0, 8.0]).show(ui, |ui| {
                ui.weak("Installed");
                ui.label(if !ver.is_empty() { format!("v{}", ver.trim_start_matches('v')) } else if busy { "checking…".into() } else { "not installed".into() });
                ui.end_row();
                ui.weak("Latest");
                ui.label(if !avail.is_empty() { avail.clone() } else if status.contains("up to date") { "same as installed".into() } else { "not checked yet".into() });
                ui.end_row();
                ui.weak("Location");
                ui.label(egui::RichText::new(setup::croc_path().display().to_string()).monospace());
                ui.end_row();
            });
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if busy {
                    ui.spinner();
                } else if !avail.is_empty() || ver.is_empty() {
                    let text = if ver.is_empty() { "↓  Install croc".to_string() } else { format!("↓  Update croc to {avail}") };
                    if ui.add(egui::Button::new(egui::RichText::new(text).strong().color(ON_ACCENT)).fill(ACCENT)).clicked() {
                        self.start_croc(ctx, true);
                    }
                } else if ui.button("⟳ Check for croc updates").clicked() {
                    self.start_croc(ctx, false);
                }
                let color = if status.starts_with("Couldn't") { BAD } else if avail.is_empty() { GOOD } else { WARN };
                ui.label(egui::RichText::new(if problem.is_empty() { status } else { problem }).color(color));
            });
            ui.add_space(4.0);
            ui.weak("Updates come straight from croc's official GitHub releases and are only installed when their SHA-256 checksum matches. Finish running transfers first: croc can't be replaced while it's in use.");
        });

        section(ui, "Croc Transfer");
        egui::Frame::group(ui.style()).inner_margin(12.0).show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            egui::Grid::new("app_info").num_columns(2).spacing([16.0, 8.0]).show(ui, |ui| {
                ui.weak("Version");
                ui.label(format!("v{}", env!("CARGO_PKG_VERSION")));
                ui.end_row();
                ui.weak("Updates");
                ui.label(if app_busy { "Checking…".into() } else if app_msg.is_empty() { "not checked yet".into() } else { app_msg });
                ui.end_row();
                ui.weak("Start menu");
                ui.horizontal(|ui| {
                    let in_menu = setup::start_menu_shortcut_path().is_some_and(|p| p.exists());
                    let text = if !shortcut.is_empty() { shortcut.clone() } else if in_menu { "In the Start menu ✔".into() } else { "Not added".into() };
                    ui.label(egui::RichText::new(text).color(if in_menu { GOOD } else { MUTED }));
                    if ui.small_button(if in_menu { "Fix shortcut" } else { "Add to Start menu" }).on_hover_text("Lets you find Croc Transfer by searching in Start").clicked() {
                        self.setup.lock().unwrap().shortcut = shortcut_message(setup::ensure_start_menu_shortcut(true));
                    }
                });
                ui.end_row();
            });
            ui.add_space(6.0);
            if ui.button("🔗 Open the project on GitHub").clicked() {
                ui.ctx().open_url(egui::OpenUrl::new_tab(format!("https://github.com/{}", setup::REPO)));
            }
        });
    }

    fn dashboard_tab(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        // shortcut: sizes come from files still on disk, folders count as 0
        let on_disk = |l: &[Recent]| l.iter().filter_map(|r| std::fs::metadata(&r.path).ok()).filter(|m| m.is_file()).map(|m| m.len()).sum::<u64>();
        let moved = on_disk(&self.recent_down) + on_disk(&self.recent_up);
        let active = self.transfers.iter().filter(|t| matches!(t.prog.lock().unwrap().status, Status::Waiting | Status::Running)).count();
        let tiles = [
            (RECV_C, "↓", self.recent_down.len().to_string(), "received"),
            (SEND_C, "↑", self.recent_up.len().to_string(), "sent"),
            (DASH_C, "◆", fmt_size(moved), "moved in total"),
            (GOOD, "⟳", active.to_string(), "active right now"),
        ];
        // two rows of two when the window is narrow, so numbers never get squeezed
        let per_row = if ui.available_width() < 600.0 { 2 } else { 4 };
        for row in tiles.chunks(per_row) {
            ui.columns(per_row, |c| {
                for (i, (color, icon, value, label)) in row.iter().enumerate() {
                    stat(&mut c[i], *color, icon, value, label);
                }
            });
        }

        section(ui, "Quick start");
        ui.columns(2, |c| {
            if card(&mut c[0], ACCENT, ON_ACCENT, "↓", "Receive a file\nGot a code? Start here", "→").clicked() {
                self.tab = Tab::Receive;
            }
            if card(&mut c[1], SURFACE, TEXT, "↑", "Send something\nPick a file or a folder", "→").clicked() {
                self.tab = Tab::Send;
            }
        });

        self.transfer_list(ui, false);
        self.transfer_list(ui, true);

        section(ui, "Recent activity");
        let mut all: Vec<(bool, &Recent)> = self.recent_down.iter().map(|r| (false, r)).chain(self.recent_up.iter().map(|r| (true, r))).collect();
        all.sort_by(|a, b| b.1.when.cmp(&a.1.when));
        if all.is_empty() {
            ui.weak("Nothing yet. Send or receive something and it shows up here.");
        }
        for (sent, r) in all.into_iter().take(8) {
            let color = if sent { SEND_C } else { RECV_C };
            ui.horizontal(|ui| {
                egui::Frame::new().fill(color.gamma_multiply(0.2)).corner_radius(6).inner_margin(egui::Margin::symmetric(8, 3)).show(ui, |ui| {
                    ui.label(egui::RichText::new(if sent { "↑ SENT" } else { "↓ RECEIVED" }).size(11.0).strong().color(color));
                });
                let exists = r.path.exists();
                let tex = if exists { self.thumbs.get(ctx, &r.path) } else { None };
                draw_thumb(ui, tex, 32.0, r.path.is_dir());
                ui.label(egui::RichText::new(file_name(&r.path)).strong());
                ui.weak(ago(r.when));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.add_enabled(exists, egui::Button::new("📂 Open")).on_disabled_hover_text("It was moved or deleted").clicked() {
                        show_in_explorer(&r.path);
                    }
                });
            });
        }
    }

    fn receive_tab(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        section(ui, "Receive a file");
        egui::Frame::group(ui.style()).inner_margin(12.0).show(ui, |ui| {
            egui::Grid::new("recv").num_columns(2).spacing([12.0, 10.0]).show(ui, |ui| {
                ui.label("Code or link");
                ui.vertical(|ui| {
                    ui.add(egui::TextEdit::singleline(&mut self.code_in).hint_text("paste a code, croc link or croc command").desired_width(380.0));
                    // show what we pulled out of a pasted link or command
                    let code = clean_code(&self.code_in);
                    if !code.is_empty() && code != self.code_in.trim() {
                        ui.label(egui::RichText::new(format!("✔ Code found: {code}")).color(GOOD));
                    }
                });
                ui.end_row();
                ui.label("Save to folder");
                ui.horizontal(|ui| {
                    ui.add(egui::TextEdit::singleline(&mut self.dest).desired_width(300.0));
                    if ui.button("📂 Browse…").clicked() {
                        if let Some(d) = rfd::FileDialog::new().set_directory(&self.dest).pick_folder() {
                            self.dest = d.to_string_lossy().into_owned();
                        }
                    }
                });
                ui.end_row();
                ui.label("Save as");
                ui.add(egui::TextEdit::singleline(&mut self.save_as).hint_text("optional, keeps the original name if empty").desired_width(380.0));
                ui.end_row();
            });
            ui.add_space(6.0);
            let ready = clean_code(&self.code_in).len() >= 6 && !self.dest.trim().is_empty();
            // a greyed-out orange button is hard to read, so show a plain readable one until a code is typed
            if ready {
                if ui.add(egui::Button::new(egui::RichText::new("↓  Receive").size(16.0).strong().color(ON_ACCENT)).fill(ACCENT)).clicked() {
                    self.start_receive(ctx);
                }
            } else {
                ui.add(egui::Button::new(egui::RichText::new("Type a code first").size(16.0).color(MUTED)).fill(SURFACE).sense(egui::Sense::hover()));
            }
        });
        self.transfer_list(ui, false);
        section(ui, "Recently downloaded");
        self.recent_list(ui, ctx, false);
    }

    fn send_tab(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        section(ui, "What to send");
        ui.horizontal(|ui| {
            if ui.button(egui::RichText::new("📄 Choose a file").size(15.0)).clicked() {
                if let Some(f) = rfd::FileDialog::new().pick_file() {
                    self.picked_file = Some(f);
                    self.root = None;
                    self.cwd = None;
                }
            }
            if ui.button(egui::RichText::new("📁 Choose a folder").size(15.0)).clicked() {
                if let Some(d) = rfd::FileDialog::new().pick_folder() {
                    self.picked_file = None;
                    self.selected.clear();
                    self.root = Some(d.clone());
                    self.open_folder(d);
                }
            }
        });

        if let Some(f) = self.picked_file.clone() {
            egui::Frame::group(ui.style()).inner_margin(12.0).show(ui, |ui| {
                ui.horizontal(|ui| {
                    let tex = self.thumbs.get(ctx, &f);
                    draw_thumb(ui, tex, 96.0, false);
                    ui.vertical(|ui| {
                        ui.label(egui::RichText::new(file_name(&f)).strong().size(16.0));
                        if let Ok(md) = std::fs::metadata(&f) {
                            ui.weak(format!("{}  ·  modified {}", fmt_size(md.len()), fmt_time(md.modified().unwrap_or(UNIX_EPOCH))));
                        }
                        ui.weak(f.parent().map(|p| p.display().to_string()).unwrap_or_default());
                        if ui.add(egui::Button::new(egui::RichText::new("⬆  Send this file").size(15.0).color(ON_ACCENT)).fill(ACCENT)).clicked() {
                            self.start_send(ctx, vec![f.clone()]);
                        }
                    });
                });
            });
        } else if self.cwd.is_some() {
            self.folder_browser(ui, ctx);
        } else {
            ui.weak("Pick one file to send, or a folder to browse and choose what to send.");
        }

        self.transfer_list(ui, true);
        section(ui, "Recently sent");
        self.recent_list(ui, ctx, true);
    }

    fn folder_browser(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let cwd = self.cwd.clone().unwrap();
        egui::Frame::group(ui.style()).inner_margin(10.0).show(ui, |ui| {
            ui.horizontal(|ui| {
                let at_root = self.root.as_ref() == Some(&cwd);
                if ui.add_enabled(!at_root, egui::Button::new("⬅ Up")).clicked() {
                    if let Some(p) = cwd.parent() {
                        self.open_folder(p.to_path_buf());
                    }
                }
                ui.label(egui::RichText::new(cwd.display().to_string()).monospace());
            });
            ui.horizontal(|ui| {
                ui.label("Sort by");
                let before = (self.sort, self.desc);
                egui::ComboBox::from_id_salt("sort")
                    .selected_text(match self.sort {
                        SortBy::Date => "Date modified",
                        SortBy::Name => "Name",
                        SortBy::Size => "Size",
                        SortBy::Type => "Type",
                    })
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut self.sort, SortBy::Date, "Date modified");
                        ui.selectable_value(&mut self.sort, SortBy::Name, "Name");
                        ui.selectable_value(&mut self.sort, SortBy::Size, "Size");
                        ui.selectable_value(&mut self.sort, SortBy::Type, "Type");
                    });
                if ui.button(if self.desc { "⬇ Newest / largest first" } else { "⬆ Oldest / smallest first" }).clicked() {
                    self.desc = !self.desc;
                }
                if before != (self.sort, self.desc) {
                    self.sort_entries();
                }
                ui.separator();
                ui.selectable_value(&mut self.grid, false, "☰ Details");
                ui.selectable_value(&mut self.grid, true, "▦ Covers");
            });
            ui.separator();

            let mut open: Option<PathBuf> = None;
            if self.entries.is_empty() {
                ui.weak("This folder is empty.");
            } else if self.grid {
                let cell = egui::vec2(130.0, 160.0);
                let per_row = ((ui.available_width() / (cell.x + 8.0)).floor() as usize).max(1);
                let rows = self.entries.len().div_ceil(per_row);
                egui::ScrollArea::vertical().id_salt("grid").max_height(420.0).show_rows(ui, cell.y + 6.0, rows, |ui, range| {
                    for r in range {
                        ui.horizontal(|ui| {
                            for e in self.entries.iter().skip(r * per_row).take(per_row) {
                                ui.allocate_ui(cell, |ui| {
                                    ui.vertical_centered(|ui| {
                                        let tex = self.thumbs.get(ctx, &e.path);
                                        if draw_thumb(ui, tex, 112.0, e.is_dir).double_clicked() && e.is_dir {
                                            open = Some(e.path.clone());
                                        }
                                        let mut on = self.selected.contains(&e.path);
                                        let name: String = if e.name.chars().count() > 16 { e.name.chars().take(15).chain(['…']).collect() } else { e.name.clone() };
                                        if ui.checkbox(&mut on, name).on_hover_text(&e.name).changed() {
                                            toggle(&mut self.selected, &e.path, on);
                                        }
                                    });
                                });
                            }
                        });
                    }
                });
            } else {
                ui.horizontal(|ui| {
                    ui.add_space(70.0);
                    for (label, s, w) in [("Name", SortBy::Name, 330.0), ("Date modified", SortBy::Date, 150.0), ("Type", SortBy::Type, 80.0), ("Size", SortBy::Size, 90.0)] {
                        let arrow = if self.sort == s { if self.desc { " ⏷" } else { " ⏶" } } else { "" };
                        if ui.add_sized([w, 18.0], egui::Button::new(egui::RichText::new(format!("{label}{arrow}")).strong()).frame(false)).clicked() {
                            if self.sort == s { self.desc = !self.desc } else { self.sort = s }
                            self.sort_entries();
                        }
                    }
                });
                egui::ScrollArea::vertical().id_salt("list").max_height(420.0).show_rows(ui, 36.0, self.entries.len(), |ui, range| {
                    for e in &self.entries[range] {
                        ui.horizontal(|ui| {
                            let mut on = self.selected.contains(&e.path);
                            if ui.checkbox(&mut on, "").changed() {
                                toggle(&mut self.selected, &e.path, on);
                            }
                            let tex = self.thumbs.get(ctx, &e.path);
                            draw_thumb(ui, tex, 32.0, e.is_dir);
                            let name = ui.add_sized([330.0, 32.0], egui::Button::new(&e.name).frame(false).truncate());
                            if name.double_clicked() && e.is_dir {
                                open = Some(e.path.clone());
                            }
                            ui.add_sized([150.0, 32.0], egui::Label::new(fmt_time(e.modified)));
                            ui.add_sized([80.0, 32.0], egui::Label::new(if e.is_dir { "Folder".into() } else { ext(&e.path).to_uppercase() }));
                            ui.add_sized([90.0, 32.0], egui::Label::new(if e.is_dir { String::new() } else { fmt_size(e.size) }));
                        });
                    }
                });
            }
            if let Some(p) = open {
                self.open_folder(p);
            }
            ui.weak("Double-click a folder to open it. Tick items to send just those.");
            ui.separator();
            ui.horizontal(|ui| {
                let root = self.root.clone().unwrap();
                if ui.add(egui::Button::new(egui::RichText::new(format!("⬆  Send whole folder \"{}\"", file_name(&root))).size(15.0).color(ON_ACCENT)).fill(ACCENT)).clicked() {
                    self.start_send(ctx, vec![root]);
                }
                let n = self.selected.len();
                if ui.add_enabled(n > 0, egui::Button::new(egui::RichText::new(format!("⬆  Send {n} selected")).size(15.0))).clicked() {
                    let mut v: Vec<PathBuf> = self.selected.drain().collect();
                    v.sort();
                    self.start_send(ctx, v);
                }
                if n > 0 && ui.button("Clear selection").clicked() {
                    self.selected.clear();
                }
            });
        });
    }

    fn transfer_list(&mut self, ui: &mut egui::Ui, sending: bool) {
        let mut remove = None;
        let list: Vec<usize> = (0..self.transfers.len()).filter(|&i| self.transfers[i].sending == sending).collect();
        if list.is_empty() {
            return;
        }
        section(ui, if sending { "Sending" } else { "Receiving" });
        for i in list {
            let t = &self.transfers[i];
            let p = t.prog.lock().unwrap();
            egui::Frame::group(ui.style()).inner_margin(10.0).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new(if sending { "↑" } else { "↓" }).size(20.0).strong().color(if sending { SEND_C } else { RECV_C }));
                    ui.label(egui::RichText::new(&t.label).strong());
                    if sending {
                        ui.label("Code:");
                        ui.label(egui::RichText::new(&t.code).monospace().size(15.0).color(ACCENT));
                        if ui.small_button("📋 Copy").clicked() {
                            ui.ctx().copy_text(t.code.clone());
                        }
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let running = matches!(p.status, Status::Waiting | Status::Running);
                        if ui.small_button(if running { "✖ Cancel" } else { "Dismiss" }).clicked() {
                            if running {
                                if let Some(c) = t.child.lock().unwrap().as_mut() {
                                    let _ = c.kill();
                                }
                            }
                            remove = Some(i);
                        }
                    });
                });
                let (text, color) = match &p.status {
                    Status::Waiting if sending => ("Waiting for the other person to enter the code…".to_string(), ACCENT),
                    Status::Waiting => ("Connecting…".to_string(), ACCENT),
                    Status::Running => (format!("{:.0}%  {}", p.percent * 100.0, p.file), if sending { SEND_C } else { RECV_C }),
                    Status::Done => ("Done ✔".to_string(), GOOD),
                    Status::Failed(e) => (e.clone(), BAD),
                    Status::Cancelled => ("Cancelled".to_string(), BAD),
                };
                let mut bar = egui::ProgressBar::new(p.percent).text(text).fill(color.gamma_multiply(0.7));
                if p.status == Status::Waiting {
                    bar = bar.animate(true);
                }
                ui.add(bar);
                if p.status == Status::Done && !sending {
                    if let Some(first) = p.results.first() {
                        if ui.button("📂 Open in File Explorer").clicked() {
                            show_in_explorer(first);
                        }
                    }
                }
            });
        }
        if let Some(i) = remove {
            let t = self.transfers.remove(i);
            let mut p = t.prog.lock().unwrap();
            if matches!(p.status, Status::Waiting | Status::Running) {
                p.status = Status::Cancelled;
            }
        }
    }

    fn recent_list(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, sending: bool) {
        let list = if sending { &self.recent_up } else { &self.recent_down };
        if list.is_empty() {
            ui.weak(if sending { "Nothing sent yet." } else { "Nothing downloaded yet." });
            return;
        }
        let mut clear = false;
        for r in list.iter().take(20) {
            ui.horizontal(|ui| {
                let exists = r.path.exists();
                let tex = if exists { self.thumbs.get(ctx, &r.path) } else { None };
                draw_thumb(ui, tex, 40.0, r.path.is_dir());
                ui.vertical(|ui| {
                    ui.label(egui::RichText::new(file_name(&r.path)).strong());
                    ui.weak(format!("{}  ·  code {}  ·  {}", ago(r.when), r.code, r.path.parent().map(|p| p.display().to_string()).unwrap_or_default()));
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.add_enabled(exists, egui::Button::new("📂 Open in File Explorer")).on_disabled_hover_text("It was moved or deleted").clicked() {
                        show_in_explorer(&r.path);
                    }
                });
            });
            ui.separator();
        }
        if ui.small_button("Clear history").clicked() {
            clear = true;
        }
        if clear {
            let (list, kind) = if sending { (&mut self.recent_up, "uploads") } else { (&mut self.recent_down, "downloads") };
            list.clear();
            save_recent(kind, list);
        }
    }
}

fn toggle(set: &mut HashSet<PathBuf>, p: &Path, on: bool) {
    if on {
        set.insert(p.to_path_buf());
    } else {
        set.remove(p);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reads_croc_progress() {
        let (f, v) = parse_progress("movie 2.mp4  45% |████      | (1.2/2.6 GB, 30 MB/s)").unwrap();
        assert_eq!(f, "movie 2.mp4");
        assert!((v - 0.45).abs() < 1e-6);
        assert!(parse_progress("Sending 1 file (12 kB)").is_none());
        assert_eq!(strip_ansi("\x1b[2Kabc"), "abc");
        assert_eq!(fmt_size(1536), "1.5 KB");
    }

    #[test]
    fn accepts_croc_links_and_commands() {
        assert_eq!(clean_code("  1234-apple-river-comet "), "1234-apple-river-comet");
        assert_eq!(clean_code("https://getcroc.com/?code=1234-apple-river"), "1234-apple-river");
        assert_eq!(clean_code("https://getcroc.com/?code=12%2Dab&x=1"), "12-ab");
        assert_eq!(clean_code("croc 1234-apple-river"), "1234-apple-river");
        assert_eq!(clean_code("CROC_SECRET=\"1234-apple-river\" croc"), "1234-apple-river");
        assert_eq!(clean_code("set CROC_SECRET=1234-apple-river && croc"), "1234-apple-river");
        assert_eq!(clean_code("croc --yes 1234-apple-river"), "1234-apple-river");
    }
}
