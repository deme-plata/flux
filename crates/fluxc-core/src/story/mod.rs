//! The read-along: Flux tells you in plain words what it is making, how long is left, and what went wrong, and draws
//! pictures of it. Asked for by Viktor on 10 December 2026, so that reading along with a build is a pleasure.
//!
//! * It only changes what is SAID. Every word of an error, every failing test and every `test result:` line still
//!   comes through untouched, because people and programs need them. The whole technical log is kept: `fluxc story log`.
//! * It is part of Flux Certified and of a new machine's full-speed days. After those, the free edition prints what
//!   it has always printed. Nothing is ever held back that anyone needs to fix a build.
//! * It steps aside for programs: a script, a pipe inside a script, CI or an MCP server gets cargo's own output.
//!   FLUX_STORY=0 always gives cargo's own output, FLUX_STORY=1 always tells the story.
//! * It can never break or slow a build: every failure in here is swallowed.

pub mod draw;
pub mod watch;
pub mod words;

use crate::pulse::{self, Pulse, UnitSample};
use serde::{Deserialize, Serialize};
use std::io::{IsTerminal, Read, Write};
use std::path::PathBuf;
use std::process::{Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};
use watch::{CargoReader, Kind, Moment, Phase, TestReader, Verdict, View};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Mode { /// cargo's own output
    Raw, /// plain lines, for Claude Code and logs
    Lines, /// a picture that grows, for a real terminal
    Live }

fn grab<T>(m: &Mutex<T>) -> MutexGuard<'_, T> { m.lock().unwrap_or_else(|e| e.into_inner()) }

pub fn dir() -> PathBuf {
    std::env::var_os("FLUX_STORY_DIR").map(PathBuf::from).unwrap_or_else(|| flux_cache::cache_dir().join("story"))
}

// ── when does it speak? ─────────────────────────────────────────────────────────────────

/// Is the one who started us a person (or Claude) typing, rather than a script or another program?
/// `chain` is our ancestors' command lines, nearest first. Pure.
pub fn typed_by_someone(chain: &[Vec<String>]) -> bool {
    const PASS: [&str; 14] = ["timeout", "nice", "ionice", "env", "time", "choom", "sudo", "stdbuf", "setsid", "nohup", "chrt", "taskset", "unshare", "systemd-run"];
    for argv in chain {
        let Some(first) = argv.first() else { return false };
        let name = first.rsplit('/').next().unwrap_or(first).trim_start_matches('-');
        if PASS.contains(&name) { continue; }
        if !["bash", "sh", "zsh", "fish", "dash", "ksh"].contains(&name) { return false; }
        // `bash -c "…"` and an interactive shell are someone typing; `bash script.sh` is a script
        for a in &argv[1..] {
            if a.starts_with('-') && !a.starts_with("--") && a.contains('c') { return true; }
            if !a.starts_with('-') { return false; }
        }
        return true;
    }
    false
}

#[cfg(target_os = "linux")]
fn ancestors() -> Vec<Vec<String>> {
    let mut out = Vec::new();
    let mut pid = unsafe { libc::getppid() };
    for _ in 0..6 {
        if pid <= 1 { break; }
        let Ok(raw) = std::fs::read(format!("/proc/{pid}/cmdline")) else { break };
        out.push(raw.split(|b| *b == 0).filter(|s| !s.is_empty()).map(|s| String::from_utf8_lossy(s).into_owned()).collect());
        let Ok(stat) = std::fs::read_to_string(format!("/proc/{pid}/stat")) else { break };
        let Some(pp) = stat.rsplit(')').next().and_then(|r| r.split_whitespace().nth(1)).and_then(|x| x.parse().ok()) else { break };
        pid = pp;
    }
    out
}
#[cfg(not(target_os = "linux"))]
fn ancestors() -> Vec<Vec<String>> { if std::io::stderr().is_terminal() { vec![vec!["sh".into()]] } else { vec![] } }

fn switched_off() -> bool { dir().join("off").exists() }

// ── who gets how much ──────────────────────────────────────────────────────────────────
//
// Flux Certified and a new machine's first days get all of it. After that the free edition gets one full show a day,
// on the house, and then a glimpse: one short line when a build worked. Three rules keep it a gift and not a nag:
//   * never sell to someone whose build just failed,
//   * mention the licence at most once a day, and only right after something nice happened,
//   * never hold back anything a person needs to fix a build.

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Share { All, Taste, Glimpse }

pub fn share_for(limited: bool, tasted_on: Option<u64>, today: u64) -> Share {
    if !limited { Share::All } else if tasted_on == Some(today) { Share::Glimpse } else { Share::Taste }
}

pub fn share() -> Share {
    let limited = matches!(crate::license::status().edition, crate::license::Edition::Limited { .. });
    let on = std::fs::read_to_string(dir().join("tasted")).ok().and_then(|t| t.trim().parse().ok());
    share_for(limited, on, day_of(now_unix()))
}

fn mark_tasted() { let _ = std::fs::create_dir_all(dir()); let _ = std::fs::write(dir().join("tasted"), day_of(now_unix()).to_string()); }

fn quiet_about_licence() -> bool { std::env::var("FLUX_LICENSE_QUIET").map(|v| v == "1").unwrap_or(false) }

/// The one friendly mention, after the day's free show.
fn on_the_house(what: &str) -> Option<String> {
    if quiet_about_licence() { return None; }
    Some(format!("   🎁 That was today's {what}, on the house. With Flux Certified it's always like this: {}", crate::license::LICENSE_URL))
}

/// What the free edition still sees after the day's show: one line, and only when something went well.
pub fn glimpse(ok: bool, target: &str, ms: u64, m: &Moment, times: &[f64]) -> Option<String> {
    if !ok { return None; }
    if let Some(b) = m.broken_for_ms { return Some(format!("🌸 It works again! It was broken {} ago.", watch::length(b))); }
    if ms < 3000 { return None; }
    let s = if times.len() >= 4 { format!("  {}", draw::spark(&times[times.len().saturating_sub(16)..])) } else { String::new() };
    Some(format!("🌸 {target} is ready.{s}"))
}

/// Does this machine get the whole read-along right now?
pub fn included() -> bool { share() != Share::Glimpse }

fn wanted() -> bool {
    match std::env::var("FLUX_STORY").ok().as_deref() {
        Some("0") | Some("off") | Some("no") => return false,
        Some("1") | Some("on") | Some("yes") => return included(),
        _ => {}
    }
    !switched_off() && std::env::var_os("CI").is_none() && included() && typed_by_someone(&ancestors())
}

/// How this build should be told. `args` are what cargo will get: anything that asks for a special format gets it raw.
pub fn mode(cmd: &str, args: &[String]) -> Mode {
    if Kind::from_cmd(cmd).is_none() { return Mode::Raw; }
    let special = args.iter().take_while(|a| *a != "--").any(|a| a.starts_with("--message-format") || a == "-v" || a == "-vv" || a == "--verbose" || a == "-q" || a == "--quiet" || a == "--help" || a == "-h")
        || args.iter().any(|a| a == "--list");
    if special || !wanted() { return Mode::Raw; }
    let dumb = std::env::var("TERM").map(|t| t == "dumb").unwrap_or(true);
    if std::io::stderr().is_terminal() && !dumb { Mode::Live } else { Mode::Lines }
}

static SPOKE: AtomicBool = AtomicBool::new(false);
/// Has the read-along told this build? Then the technical one-liners stay quiet.
pub fn spoke() -> bool { SPOKE.load(Ordering::Relaxed) }
/// Would it, for a plain build? (For messages printed before cargo starts.)
pub fn speaking() -> bool { wanted() }

// ── what it remembers ───────────────────────────────────────────────────────────────────

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Memory {
    pub ts: u64, pub what: String, pub target: String, #[serde(default)] pub release: bool, #[serde(default)] pub place: String,
    pub ok: bool, pub ms: u64, #[serde(default)] pub made: u32, #[serde(default)] pub total: u32, #[serde(default)] pub passed: u32, #[serde(default)] pub failed: u32, #[serde(default)] pub remarks: u32,
}

fn history_file() -> PathBuf { dir().join("history.jsonl") }

pub fn history() -> Vec<Memory> {
    std::fs::read_to_string(history_file()).unwrap_or_default().lines().filter_map(|l| serde_json::from_str(l).ok()).collect()
}

fn remember(m: &Memory) {
    let f = history_file();
    let _ = std::fs::create_dir_all(dir());
    if std::fs::metadata(&f).map(|x| x.len() > 600_000).unwrap_or(false) {
        let all = std::fs::read_to_string(&f).unwrap_or_default();
        let keep: Vec<&str> = all.lines().rev().take(1500).collect();
        let t = f.with_extension("tmp");
        if std::fs::write(&t, keep.into_iter().rev().map(|l| format!("{l}\n")).collect::<String>()).is_ok() { let _ = std::fs::rename(&t, &f); }
    }
    if let (Ok(l), Ok(mut o)) = (serde_json::to_string(m), std::fs::OpenOptions::new().create(true).append(true).open(&f)) { let _ = o.write_all(format!("{l}\n").as_bytes()); }
}

fn same(a: &Memory, b: &Memory) -> bool { a.what == b.what && a.target == b.target && a.release == b.release && a.place == b.place }

/// How long this usually takes: the middle of the last seven times it worked and had something to make.
pub fn usual(h: &[Memory], now: &Memory) -> Option<u64> {
    let mut v: Vec<u64> = h.iter().rev().filter(|m| same(m, now) && m.ok && m.made > 0).take(7).map(|m| m.ms).collect();
    if v.len() < 2 { return None; }
    v.sort_unstable();
    Some(v[v.len() / 2])
}

pub fn moment(h: &[Memory], now: &Memory) -> Moment {
    let mut m = Moment::default();
    if now.ok {
        let mine: Vec<&Memory> = h.iter().rev().filter(|x| x.target == now.target && x.place == now.place).collect();
        let broken: Vec<&&Memory> = mine.iter().take_while(|x| !x.ok).collect();
        if let Some(first) = broken.last() {
            let ago = now.ts.saturating_sub(first.ts);
            if ago < 86_400 { m.broken_for_ms = Some(ago * 1000); }
        }
        m.streak = 1 + h.iter().rev().take_while(|x| x.ok).count() as u32;
    }
    m
}

fn now_unix() -> u64 { std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0) }

fn place() -> String { std::env::current_dir().map(|p| p.display().to_string()).unwrap_or_default() }

fn name_in(manifest: &str) -> Option<String> {
    let t: toml::Value = toml::from_str(&std::fs::read_to_string(manifest).ok()?).ok()?;
    t.get("package")?.get("name")?.as_str().map(str::to_string)
}

fn target_name(package: Option<&str>) -> String {
    match package {
        Some(p) if p != "<workspace>" => p.replace('+', " and "),
        _ => name_in("Cargo.toml").or_else(|| std::env::current_dir().ok()?.file_name().map(|n| n.to_string_lossy().into_owned())).unwrap_or_else(|| "everything".into()),
    }
}

/// The one line a status bar shows.
fn set_line(s: &str) {
    let f = dir().join("line");
    let t = dir().join(format!("line.{}", std::process::id()));
    if std::fs::write(&t, format!("{s}\n")).is_ok() { let _ = std::fs::rename(&t, &f); }
}

// ── the screen ──────────────────────────────────────────────────────────────────────────

struct Screen { mode: Mode, drawn: usize, colour: bool, told_window: Option<(u32, Phase)> }

/// A terminal that understands more than plain text (nearly all of them do; the bare Linux console doesn't).
fn fancy() -> bool { std::env::var("TERM").map(|t| t != "linux" && t != "dumb").unwrap_or(false) }

impl Screen {
    fn clear(&mut self) {
        if self.drawn > 0 {
            let mut s = String::from("\r\x1b[2K");
            for _ in 1..self.drawn { s.push_str("\x1b[1A\x1b[2K"); }
            let _ = std::io::stderr().write_all(s.as_bytes());
            self.drawn = 0;
        }
    }
    fn draw(&mut self, lines: &[String]) {
        // "synchronized output": the terminal shows the new picture in one go, so nothing flickers
        let mut s = String::from("\x1b[?2026h");
        if self.drawn > 0 { s.push_str("\r\x1b[2K"); for _ in 1..self.drawn { s.push_str("\x1b[1A\x1b[2K"); } }
        s.push_str(&lines.join("\n"));
        s.push_str("\x1b[?2026l");
        let _ = std::io::stderr().write_all(s.as_bytes());
        let _ = std::io::stderr().flush();
        self.drawn = lines.len();
    }
    /// How far along we are, in the window's title and (Windows Terminal, Ghostty, WezTerm…) on the taskbar.
    fn tell_window(&mut self, v: &View) {
        if !fancy() { return; }
        let pct = if v.total > 0 { (v.done * 100 / v.total).min(100) } else { 0 };
        let now = (pct, v.phase);
        if self.told_window == Some(now) { return; }
        let first = self.told_window.is_none();
        self.told_window = Some(now);
        let bar = if v.total > 0 && v.phase == Phase::Making { format!("1;{pct}") } else { "3;0".into() };
        let title = if v.total > 0 { format!("🌱 {} {pct}%", v.target) } else { format!("🌱 {}", v.target) };
        let _ = std::io::stderr().write_all(format!("{}\x1b]2;{title}\x1b\\\x1b]9;4;{bar}\x1b\\", if first { "\x1b[22;2t" } else { "" }).as_bytes());
    }
    /// Give the window back as it was.
    fn leave_window(&mut self) {
        if self.told_window.take().is_some() { let _ = std::io::stderr().write_all(b"\x1b]9;4;0;0\x1b\\\x1b[23;2t"); }
    }
    fn say(&mut self, l: &str) { self.clear(); let _ = std::io::stderr().write_all(format!("{l}\n").as_bytes()); }
    fn pass_err(&mut self, l: &str) { self.say(l) }
    fn pass_out(&mut self, l: &str) { self.clear(); let mut o = std::io::stdout(); let _ = o.write_all(format!("{l}\n").as_bytes()); let _ = o.flush(); }
}

fn columns_wide() -> usize {
    #[cfg(unix)]
    unsafe {
        let mut ws: libc::winsize = std::mem::zeroed();
        for fd in [2, 1] { if libc::ioctl(fd, libc::TIOCGWINSZ, &mut ws) == 0 && ws.ws_col > 0 { return (ws.ws_col as usize).clamp(40, 120); } }
    }
    78
}

fn may_colour() -> bool { std::env::var_os("NO_COLOR").is_none() && (std::env::var("FLUX_STORY_COLOUR").map(|v| v == "1").unwrap_or(false)) }
fn colour_on(tty: bool) -> bool { std::env::var_os("NO_COLOR").is_none() && (tty || may_colour()) }

fn live_picture(v: &mut View, elapsed: u64, tick: u64, colour: bool, wide: usize) -> Vec<String> {
    let cut = |s: String| if s.chars().count() > wide - 2 { s.chars().take(wide - 3).collect::<String>() + "…" } else { s };
    let mut out = vec![cut(format!("  {}", watch::opening(v)))];
    let w = (wide.saturating_sub(34)).clamp(12, 44);
    let count = if v.total > 0 { format!("{} of {}", v.done, v.total) } else { String::new() };
    let left = match v.usual_ms { Some(u) if elapsed + 2000 < u && v.phase == Phase::Making => format!(", {} left", watch::about(u - elapsed)), _ => String::new() };
    out.push(format!("  {}  {count}{left}", watch::garden(v.done, v.total, w, colour)));
    let dots = ["", ".", "..", "..."][(tick / 4 % 4) as usize];
    let say = match v.phase {
        Phase::Starting => format!("Having a look{dots}"),
        Phase::Fetching => format!("Fetching a few pieces from the internet{dots}"),
        Phase::Waiting => format!("Another build is using the workshop. Flux goes next{dots}"),
        Phase::Trying => if v.passed > 0 { format!("Trying it out: {} tests passed so far{dots}", v.passed) } else { format!("Everything is made. Trying it out now{dots}") },
        Phase::Making => {
            let i = if v.now.is_empty() { 0 } else { (tick / 20) as usize % v.now.len() };
            match v.now.get(i) { Some(n) => match words::piece(n) { Some(w) => format!("Right now: {n}, which {w}"), None => format!("Right now: {n}") }, None => format!("Nearly there{dots}") }
        }
    };
    out.push(cut(format!("  {say}")));
    out
}

// ── the build itself ────────────────────────────────────────────────────────────────────

struct Told { view: View, mode: Mode, taste: bool, what: String, target: String, release: bool, history: Vec<Memory>, inv: String }
static TOLD: Mutex<Option<Told>> = Mutex::new(None);

struct Lines { part: Vec<u8> }
impl Lines {
    fn new() -> Lines { Lines { part: Vec::new() } }
    /// Cut what has arrived into whole lines (a carriage return ends one too: cargo's progress uses it).
    fn feed(&mut self, chunk: &[u8], each: &mut dyn FnMut(&str)) {
        for &b in chunk {
            if b == b'\n' || b == b'\r' { let l = String::from_utf8_lossy(&self.part).into_owned(); self.part.clear(); each(&l); } else { self.part.push(b); }
        }
    }
    fn end(&mut self, each: &mut dyn FnMut(&str)) { if !self.part.is_empty() { let l = String::from_utf8_lossy(&self.part).into_owned(); self.part.clear(); each(&l); } }
}

/// Ctrl-C in the middle of the picture: wipe it, give the window back, and stop the way Ctrl-C always stops.
#[cfg(unix)]
extern "C" fn tidy_and_stop(sig: libc::c_int) {
    let bye = b"\r\x1b[2K\x1b[1A\x1b[2K\x1b[1A\x1b[2K\x1b]9;4;0;0\x1b\\\x1b[23;2t\x1b[?2026l";
    unsafe {
        let _ = libc::write(2, bye.as_ptr() as *const libc::c_void, bye.len());
        libc::signal(sig, libc::SIG_DFL);
        libc::raise(sig);
    }
}

/// Run cargo and tell the story of it. The caller still calls `pulse_end`, and then [`finish`].
pub fn run(cmd: &mut Command, pi: &mut crate::PulseInvocation, what: &str, package: Option<&str>, release: bool, mode: Mode) -> std::io::Result<ExitStatus> {
    let kind = Kind::from_cmd(what).unwrap_or(Kind::Build);
    let target = target_name(package);
    let taste = share() == Share::Taste;
    if taste { mark_tasted(); }
    let past = history();
    let me = Memory { what: what.into(), target: target.clone(), release, place: place(), ..Default::default() };
    let view = Arc::new(Mutex::new(View::new(kind, &target, usual(&past, &me))));
    let colour = colour_on(mode == Mode::Live);
    let screen = Arc::new(Mutex::new(Screen { mode, drawn: 0, colour, told_window: None }));
    let _ = std::fs::create_dir_all(dir());
    let log = Arc::new(Mutex::new(std::fs::File::create(dir().join("last.log")).ok()));
    if std::env::var_os("CARGO_TERM_PROGRESS_WHEN").is_none() { cmd.env("CARGO_TERM_PROGRESS_WHEN", "always").env("CARGO_TERM_PROGRESS_WIDTH", "240"); }
    if colour && std::env::var_os("CARGO_TERM_COLOR").is_none() { cmd.env("CARGO_TERM_COLOR", "always"); }
    cmd.stderr(Stdio::piped());
    if kind == Kind::Test { cmd.stdout(Stdio::piped()); }
    let t0 = Instant::now();
    let mut child = cmd.spawn()?;
    SPOKE.store(true, Ordering::Relaxed);
    #[cfg(unix)]
    if mode == Mode::Live && fancy() {
        let f: extern "C" fn(libc::c_int) = tidy_and_stop;
        for sig in [libc::SIGINT, libc::SIGTERM] { unsafe { libc::signal(sig, f as *const () as libc::sighandler_t); } }
    }

    let keep = |log: &Arc<Mutex<Option<std::fs::File>>>, l: &str| { if l.contains("Building [") { return; } if let Some(f) = grab(log).as_mut() { let _ = f.write_all(format!("{l}\n").as_bytes()); } };

    let err = child.stderr.take().map(|mut e| {
        let (view, screen, log) = (view.clone(), screen.clone(), log.clone());
        std::thread::spawn(move || {
            let mut waits = pulse::LockWaits::default();
            let mut reader = CargoReader::default();
            let mut lines = Lines::new();
            let mut since: Option<(Instant, bool)> = None;
            let mut each = |l: &str| {
                keep(&log, l);
                let plain = watch::strip_ansi(l);
                if let Some((t, pkg)) = since.take() { let ms = t.elapsed().as_millis() as u64; if pkg { waits.package_cache_ms += ms } else { waits.build_dir_ms += ms } }
                if plain.contains("Blocking waiting for file lock") { since = Some((Instant::now(), plain.contains("package cache"))); }
                if plain.contains("error: test failed") { waits.tests_failed = true; }
                let verdict = reader.line(l, &mut grab(&view));
                if verdict == Verdict::Show { grab(&screen).pass_err(l); }
            };
            let mut buf = [0u8; 8192];
            loop { match e.read(&mut buf) { Ok(0) | Err(_) => break, Ok(n) => lines.feed(&buf[..n], &mut each) } }
            lines.end(&mut each);
            waits
        })
    });
    let out = child.stdout.take().map(|mut o| {
        let (view, screen, log) = (view.clone(), screen.clone(), log.clone());
        std::thread::spawn(move || {
            let mut reader = TestReader::default();
            let mut lines = Lines::new();
            let mut each = |l: &str| {
                keep(&log, l);
                let verdict = reader.line(l, &mut grab(&view));
                if verdict == Verdict::Show { grab(&screen).pass_out(l); }
            };
            let mut buf = [0u8; 8192];
            loop { match o.read(&mut buf) { Ok(0) | Err(_) => break, Ok(n) => lines.feed(&buf[..n], &mut each) } }
            lines.end(&mut each);
        })
    });

    let stop = Arc::new(AtomicBool::new(false));
    let ticker = {
        let (view, screen, stop) = (view.clone(), screen.clone(), stop.clone());
        std::thread::spawn(move || {
            let (mut tick, mut opened, mut last_said, mut last_line) = (0u64, false, Instant::now(), Instant::now() - Duration::from_secs(9));
            let mut said = String::new();
            while !stop.load(Ordering::Relaxed) {
                std::thread::sleep(Duration::from_millis(100));
                if stop.load(Ordering::Relaxed) { break; }
                tick += 1;
                let elapsed = t0.elapsed().as_millis() as u64;
                if elapsed < 900 { continue; }
                let mut v = grab(&view).clone();
                if last_line.elapsed() > Duration::from_secs(1) {
                    last_line = Instant::now();
                    let bit = if v.total > 1 { format!("  {}  {} of {}", watch::garden(v.done, v.total, 12, false), v.done, v.total) } else { String::new() };
                    set_line(&format!("🌱 {} {}{bit}", match v.kind { Kind::Build => "building", Kind::Check => "checking", Kind::Test => "testing" }, v.target));
                }
                let mut s = grab(&screen);
                if s.mode == Mode::Live {
                    let c = s.colour;
                    let pic = live_picture(&mut v, elapsed, tick, c, columns_wide());
                    s.tell_window(&v);
                    s.draw(&pic);
                    continue;
                }
                if !opened { opened = true; last_said = Instant::now(); s.say(&watch::opening(&v)); continue; }
                let pause = match elapsed { 0..=20_000 => 6, 20_001..=120_000 => 15, 120_001..=600_000 => 30, _ => 60 };
                if last_said.elapsed() >= Duration::from_secs(pause) {
                    let mut real = grab(&view);
                    if let Some(l) = watch::progress(&mut real, elapsed) { drop(real); if l != said { last_said = Instant::now(); s.say(&format!("   {l}")); said = l; } }
                }
            }
        })
    };

    let status = child.wait();
    if let Some(h) = err { if let Ok(w) = h.join() { pi.waits = w; } }
    if let Some(h) = out { let _ = h.join(); }
    stop.store(true, Ordering::Relaxed);
    let _ = ticker.join();
    #[cfg(unix)]
    if mode == Mode::Live { for sig in [libc::SIGINT, libc::SIGTERM] { unsafe { libc::signal(sig, libc::SIG_DFL); } } }
    { let mut s = grab(&screen); s.clear(); s.leave_window(); }
    let view = grab(&view).clone();
    *grab(&TOLD) = Some(Told { view, mode, taste, what: what.into(), target, release, history: past, inv: pi.inv.clone() });
    status
}

/// The pieces of one build, in the order they were begun: (name, start, end), counted from the first one's start.
pub fn pieces_of(inv: &str) -> (Vec<(String, u64, u64)>, u64) {
    let (y, m, d) = pulse::civil_date(now_unix());
    let f = pulse::pulse_dir().join(format!("units-{y:04}-{m:02}-{d:02}.jsonl"));
    let units: Vec<UnitSample> = std::fs::read_to_string(f).unwrap_or_default().lines().filter(|l| l.contains(inv)).filter_map(|l| serde_json::from_str(l).ok()).filter(|u: &UnitSample| u.inv == inv && u.outcome == "compiled" && u.end_ms > 0).collect();
    let Some(t0) = units.iter().map(|u| u.end_ms.saturating_sub(u.wall_ms)).min() else { return (vec![], 0) };
    let end = units.iter().map(|u| u.end_ms).max().unwrap_or(t0) - t0;
    let mut v: Vec<(String, u64, u64)> = units.iter().filter(|u| u.crate_name != "build_script_build").map(|u| (u.pkg.clone(), u.end_ms.saturating_sub(u.wall_ms) - t0, u.end_ms - t0)).collect();
    v.sort_by_key(|x| x.1);
    (v, end)
}

/// How many little set-up programs (build scripts) were made in this build.
fn set_up_steps(inv: &str) -> u32 {
    let (y, m, d) = pulse::civil_date(now_unix());
    std::fs::read_to_string(pulse::pulse_dir().join(format!("units-{y:04}-{m:02}-{d:02}.jsonl"))).unwrap_or_default().lines().filter(|l| l.contains(inv) && l.contains("\"build_script_")).count() as u32
}

/// The slowest few of them, back in the order they were begun.
fn slowest(mut v: Vec<(String, u64, u64)>, n: usize) -> Vec<(String, u64, u64)> {
    v.sort_by_key(|x| std::cmp::Reverse(x.2 - x.1));
    v.truncate(n);
    v.sort_by_key(|x| x.1);
    v
}

fn short_length(ms: u64) -> String { let s = ms as f64 / 1000.0; if s < 10.0 { format!("{s:.1} s") } else if s < 90.0 { format!("{s:.0} s") } else { format!("{} min", ((s / 60.0) * 10.0).round() / 10.0) } }

/// The end of every build. Remembers it, and when the read-along told it, says the last words and draws the picture.
pub fn finish(p: Option<&Pulse>, what: &str, package: Option<&str>, release: bool, ok: bool, wall_ms: u64) {
    let told = grab(&TOLD).take();
    let compiled = p.map(|x| x.units_compiled as u32).unwrap_or(0);
    let Some(t) = told else {
        if Kind::from_cmd(what).is_some() {
            let me = Memory { ts: now_unix(), what: what.into(), target: target_name(package), release, place: place(), ok, ms: wall_ms, made: compiled, ..Default::default() };
            if share() == Share::Glimpse && std::env::var("FLUX_STORY").ok().as_deref() != Some("0") && !switched_off() && std::env::var_os("CI").is_none() && typed_by_someone(&ancestors()) {
                let h = history();
                let mut t: Vec<f64> = h.iter().filter(|x| same(x, &me) && x.ok && x.made > 0).map(|x| x.ms as f64).collect();
                t.push(wall_ms as f64);
                if let Some(g) = glimpse(ok, &me.target, wall_ms, &moment(&h, &me), &t) { eprintln!("{g}"); }
            }
            remember(&Memory { ts: now_unix(), what: what.into(), target: target_name(package), release, place: place(), ok, ms: wall_ms, made: compiled, ..Default::default() });
        }
        return;
    };
    let mut t = t;
    // What was really made: rustc ran for `compiled` pieces, Flux's own store gave `restored`, and every set-up step
    // that was made was also run once. The rest of cargo's count was lying there ready.
    let scripts = set_up_steps(&t.inv);
    if let Some(p) = p { t.view.already = t.view.total.saturating_sub((p.units_compiled + p.units_restored) as u32 + scripts); }
    if t.view.already * 2 < t.view.total { t.view.already = 0; }
    t.view.old_remarks = t.history.iter().rev().find(|x| x.what == t.what && x.target == t.target && x.place == place()).map(|x| x.remarks == t.view.remarks).unwrap_or(false);
    let v = &t.view;
    let m = Memory { ts: now_unix(), what: t.what.clone(), target: t.target.clone(), release: t.release, place: place(), ok, ms: wall_ms, made: v.made.max(compiled), total: v.total, passed: v.passed, failed: v.failed, remarks: v.remarks };
    let slower = p.filter(|x| x.verdict == "heavier").and_then(|x| x.regressions.first()).filter(|u| u.cpu_ms > u.typical_ms + 3000).map(|u| (u.unit.clone(), u.typical_ms, u.cpu_ms));
    let words = watch::ending(v, ok, wall_ms, &moment(&t.history, &m), slower);
    let colour = colour_on(t.mode == Mode::Live);
    if ok && wall_ms >= 6000 && v.made >= 3 {
        let (all, total) = pieces_of(&t.inv);
        let rows = slowest(all, if t.mode == Mode::Live { 8 } else { 5 });
        if rows.len() >= 3 && total > 0 {
            eprintln!();
            for l in draw::waterfall(&rows, total, columns_wide(), &short_length, colour) { eprintln!("{l}"); }
            eprintln!();
        }
    }
    if t.mode == Mode::Live && ok && wall_ms >= 6000 && v.made > 0 { bloom(colour); }
    for l in &words { eprintln!("{l}"); }
    if t.mode == Mode::Live && wall_ms >= 30_000 && std::env::var("FLUX_STORY_DING").ok().as_deref() != Some("0") {
        // you may have gone for coffee: a soft bell, and a message where the terminal can show one
        let _ = std::io::stderr().write_all(if fancy() { format!("\x1b]9;{}\x07\x07", words.first().map(String::as_str).unwrap_or("Flux is done")).into_bytes() } else { b"\x07".to_vec() }.as_slice());
    }
    if ok && m.made > 0 {
        let mut times: Vec<f64> = t.history.iter().filter(|x| same(x, &m) && x.ok && x.made > 0).map(|x| x.ms as f64).collect();
        times.push(wall_ms as f64);
        if times.len() >= 5 { let k = times.len().saturating_sub(24); eprintln!("   {}  the last {} times, this one is on the right", draw::spark(&times[k..]), times.len() - k); }
    }
    if t.taste && ok { if let Some(l) = on_the_house("read-along") { eprintln!("{l}"); } }
    let last = words.first().cloned().unwrap_or_default();
    set_line(&last);
    remember(&m);
}

/// The garden in full bloom: a light runs through it once, and it stays on the screen.
fn bloom(colour: bool) {
    let w = columns_wide().saturating_sub(34).clamp(12, 44);
    let mut e = std::io::stderr();
    for step in 0..=w / 2 + 2 {
        let _ = e.write_all(format!("\r\x1b[2K  {}", watch::garden_lit(w, Some(step * 2), colour)).as_bytes());
        let _ = e.flush();
        std::thread::sleep(Duration::from_millis(28));
    }
    let _ = e.write_all(format!("\r\x1b[2K  {}\n", watch::garden_lit(w, None, colour)).as_bytes());
}

/// The guard's warning, for people.
pub fn guard_words(g: &crate::magic::Guard) -> String {
    let why = g.refuse_reasons.first().or_else(|| g.warn_reasons.first()).map(String::as_str).unwrap_or("");
    if g.verdict == "refuse" {
        if g.effective_available_gb < g.floor_gb {
            if !g.guarded {
                return format!("🛑 Flux didn't start, because this computer is nearly out of memory: {:.1} GB is free, and Flux wants {:.1} GB before it begins.\n   Close a program or two and try again. To build anyway: FLUX_GUARD=warn fluxc build", g.effective_available_gb.max(0.0), g.floor_gb);
            }
            return format!("🛑 Flux didn't start. This machine has {:.0} GB of free memory, and a build needs {:.0}. Starting now could push another program over.", g.effective_available_gb.max(0.0), g.floor_gb);
        }
        return "🛑 Flux didn't start, to keep the other programs on this machine safe.".into();
    }
    // once every three hours is enough to know that the machine is busy
    let f = dir().join("warned");
    if std::fs::metadata(&f).and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).map(|a| a < Duration::from_secs(3 * 3600)).unwrap_or(false) { return String::new(); }
    let _ = std::fs::create_dir_all(dir());
    let _ = std::fs::write(&f, "");
    if why.contains("swap") { "🛡 This machine is nearly full, so Flux will step aside first if memory runs out.".into() } else { "🛡 This machine is busy, so this may take a little longer.".into() }
}

// ── `fluxc story` ───────────────────────────────────────────────────────────────────────

fn not_included() -> i32 {
    println!("🌱 You've had today's picture. Tomorrow there's a new one, on the house.");
    if !quiet_about_licence() { println!("   With Flux Certified you can look as often as you like: {}", crate::license::LICENSE_URL); }
    1
}

fn day_of(ts: u64) -> u64 { (ts as i64 + local_offset(ts)) as u64 / 86_400 }

fn local_offset(ts: u64) -> i64 {
    #[cfg(unix)]
    unsafe {
        let t = ts as libc::time_t;
        let mut tm: libc::tm = std::mem::zeroed();
        if !libc::localtime_r(&t, &mut tm).is_null() { return tm.tm_gmtoff as i64; }
    }
    let _ = ts; 0
}

fn times(n: usize) -> String { match n { 1 => "once".into(), 2 => "twice".into(), n => format!("{n} times") } }

pub fn look_back(h: &[Memory], now: u64) -> Vec<String> {
    let today: Vec<&Memory> = h.iter().filter(|m| day_of(m.ts) == day_of(now)).collect();
    if today.is_empty() { return vec!["🌱 Nothing built yet today.".into()]; }
    let good = today.iter().filter(|m| m.ok).count();
    let bad = today.len() - good;
    let mut out = vec![format!("🌱 Today Flux has worked for you {}. {}", times(today.len()), match (good, bad) { (_, 0) => "Everything went well.".to_string(), (0, b) => format!("{} still need a fix.", if b == 1 { "That one does".into() } else { format!("All {b}") }).replace("does still need", "still needs"), (g, b) => format!("{g} went well, {b} needed a fix.") })];
    let mut per: Vec<(String, usize)> = Vec::new();
    for m in &today { match per.iter_mut().find(|x| x.0 == m.target) { Some(x) => x.1 += 1, None => per.push((m.target.clone(), 1)) } }
    per.sort_by_key(|x| std::cmp::Reverse(x.1));
    let top: Vec<String> = per.iter().take(3).map(|(n, c)| format!("{n} ({})", times(*c))).collect();
    out.push(format!("   Mostly {}.", top.join(", ")));
    let sum: u64 = today.iter().map(|m| m.ms).sum();
    let tests: u32 = today.iter().map(|m| m.passed).sum();
    out.push(format!("   You waited {} in all{}.", watch::length(sum), if tests > 0 { format!(", and {} tests passed", draw::number(tests as f64)) } else { String::new() }));
    out
}

pub fn cli(args: &[String]) -> i32 {
    let sub = args.first().map(String::as_str).unwrap_or("");
    match sub {
        "off" => { let _ = std::fs::create_dir_all(dir()); let _ = std::fs::write(dir().join("off"), "switched off with `fluxc story off`\n"); println!("The read-along is off. Turn it back on with: fluxc story on"); 0 }
        "on" => { let _ = std::fs::remove_file(dir().join("off")); if !included() { return not_included(); } println!("🌱 The read-along is on."); 0 }
        "log" => match std::fs::read_to_string(dir().join("last.log")) { Ok(t) => { print!("{t}"); 0 } Err(_) => { println!("No build to show yet."); 1 } },
        "line" => {
            let f = dir().join("line");
            let fresh = std::fs::metadata(&f).and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).map(|a| a < Duration::from_secs(1800)).unwrap_or(false);
            if fresh { print!("{}", std::fs::read_to_string(&f).unwrap_or_default()); } else { println!("{}", look_back(&history(), now_unix()).first().cloned().unwrap_or_default()); }
            0
        }
        "explain" => match args.get(1).and_then(|c| words::trouble(Some(c), "")) { Some(w) => { println!("In plain words: {w}."); 0 } None => { println!("Flux doesn't know that one yet. Rust's own explanation: rustc --explain {}", args.get(1).map(String::as_str).unwrap_or("E0308")); 1 } },
        "what" => match args.get(1) { Some(n) => { match words::piece(n) { Some(w) => println!("{n} {w}."), None => println!("Flux doesn't know that piece yet.") } 0 } None => 1 },
        _ => {
            if !included() { return not_included(); }
            let h = history();
            println!();
            for l in look_back(&h, now_unix()) { println!("{l}"); }
            let recent: Vec<(String, f64)> = h.iter().rev().take(24).rev().map(|m| { let t = (m.ts as i64 + local_offset(m.ts)) as u64; let name = if day_of(m.ts) == day_of(now_unix()) { format!("{:02}:{:02}", t % 86_400 / 3600, t % 3600 / 60) } else { day_name(t / 86_400, true) }; (name, m.ms as f64 / 1000.0) }).collect();
            if recent.len() >= 3 {
                println!("\n   How long each one took, in seconds\n");
                for l in draw::columns(&recent, 6, columns_wide(), None, colour_on(std::io::stdout().is_terminal())) { println!("{l}"); }
            }
            println!("\n   More pictures: fluxc draw");
            0
        }
    }
}

// ── `fluxc draw` ────────────────────────────────────────────────────────────────────────

fn opt<'a>(args: &'a [String], key: &str) -> Option<&'a str> { args.iter().position(|a| a == key).and_then(|i| args.get(i + 1)).map(String::as_str) }

/// "name,value" lines (comma, tab or the last space) into rows. A line whose last part is not a number is skipped.
pub fn rows_from(text: &str) -> Vec<(String, f64)> {
    text.lines().filter_map(|l| {
        let l = l.trim();
        let (n, v) = l.rsplit_once([',', '\t', ';']).or_else(|| l.rsplit_once(char::is_whitespace))?;
        let v: f64 = v.trim().trim_end_matches('%').replace('_', "").parse().ok()?;
        v.is_finite().then(|| (n.trim().trim_matches('"').to_string(), v))
    }).collect()
}

/// A small, polite reader for a node on this machine: one address, the first part of the answer, two seconds.
fn ask(base: &str, path: &str, enough: usize) -> Option<String> {
    let host = base.trim_start_matches("http://").trim_end_matches('/');
    let addr = std::net::ToSocketAddrs::to_socket_addrs(host).ok()?.next()?;
    let mut s = std::net::TcpStream::connect_timeout(&addr, Duration::from_secs(2)).ok()?;
    s.set_read_timeout(Some(Duration::from_secs(4))).ok()?;
    s.write_all(format!("GET {path} HTTP/1.0\r\nHost: {host}\r\nConnection: close\r\n\r\n").as_bytes()).ok()?;
    let (mut got, mut buf) = (Vec::new(), [0u8; 8192]);
    while got.len() < enough { match s.read(&mut buf) { Ok(0) | Err(_) => break, Ok(n) => got.extend_from_slice(&buf[..n]) } }
    Some(String::from_utf8_lossy(&got).into_owned())
}

/// The number after `"key":` in a piece of JSON that may have been cut short.
pub fn number_after(t: &str, key: &str) -> Option<u64> {
    let i = t.find(&format!("\"{key}\":"))? + key.len() + 3;
    let d: String = t[i..].trim_start().chars().take_while(char::is_ascii_digit).collect();
    d.parse().ok()
}

const NODE: &str = "127.0.0.1:8080";

fn node_height(base: &str) -> Option<u64> { number_after(&ask(base, "/api/v1/status", 60_000)?, "current_height") }
fn block(base: &str, h: u64) -> Option<(u64, u64)> { let t = ask(base, &format!("/api/v1/blocks/{h}"), 12_000)?; Some((number_after(&t, "timestamp")?, number_after(&t, "coinbase_count").unwrap_or(0))) }

/// Blocks made each second, day by day, from a handful of blocks spread over the days. (day number, blocks a second)
pub fn pace(samples: &[(u64, u64)]) -> Vec<(u64, f64)> {
    let mut s = samples.to_vec();
    s.sort_unstable();
    s.dedup_by_key(|x| x.1);
    if s.len() < 2 { return vec![]; }
    let at = |t: u64| -> f64 { let i = s.partition_point(|x| x.1 < t).clamp(1, s.len() - 1); let (a, b) = (s[i - 1], s[i]); a.0 as f64 + (t as f64 - a.1 as f64) * (b.0 - a.0) as f64 / (b.1 - a.1).max(1) as f64 };
    let (first, last) = (s[0].1 / 86_400 + 1, s[s.len() - 1].1 / 86_400);
    (first..last).map(|d| (d, (at((d + 1) * 86_400) - at(d * 86_400)) / 86_400.0)).collect()
}

const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
fn day_name(day: u64, with_month: bool) -> String { let (_, m, d) = pulse::civil_date(day * 86_400); if with_month || d == 1 { format!("{d} {}", MONTHS[(m as usize - 1).min(11)]) } else { d.to_string() } }
fn day_names(days: &[(u64, f64)]) -> Vec<(String, f64)> { let n = days.len(); days.iter().enumerate().map(|(i, (d, v))| (day_name(*d, i == 0 || i + 1 == n), *v)).collect() }

fn work_by_day() -> Vec<(u64, f64)> {
    let mut v: Vec<(u64, f64)> = Vec::new();
    for e in std::fs::read_dir(pulse::pulse_dir()).into_iter().flatten().flatten() {
        let n = e.file_name().to_string_lossy().into_owned();
        let Some(_) = n.strip_prefix("units-").and_then(|x| x.strip_suffix(".jsonl")) else { continue };
        for l in std::fs::read_to_string(e.path()).unwrap_or_default().lines() {
            let (Some(ts), Some(cpu)) = (number_after(l, "ts"), number_after(l, "cpu_ms")) else { continue };
            let d = ts / 86_400;
            match v.iter_mut().find(|x| x.0 == d) { Some(x) => x.1 += cpu as f64 / 60_000.0, None => v.push((d, cpu as f64 / 60_000.0)) }
        }
    }
    v.sort_by_key(|x| x.0);
    let Some((a, b)) = v.first().map(|x| x.0).zip(v.last().map(|x| x.0)) else { return vec![] };
    (a..=b).map(|d| (d, v.iter().find(|x| x.0 == d).map(|x| x.1).unwrap_or(0.0))).collect()
}

pub fn cli_draw(args: &[String]) -> i32 {
    let s = share();
    if s == Share::Glimpse && !args.is_empty() { return not_included(); }
    let code = draw_it(args);
    if s == Share::Taste && code == 0 && !args.is_empty() {
        mark_tasted();
        println!("\n   drawn by Flux · fluxapp.xyz");
        if let Some(l) = on_the_house("picture") { println!("{l}"); }
    }
    code
}

fn draw_it(args: &[String]) -> i32 {
    let colour = if args.iter().any(|a| a == "--colour" || a == "--color") { true } else { colour_on(std::io::stdout().is_terminal()) };
    let wide = opt(args, "--width").and_then(|w| w.parse().ok()).unwrap_or_else(columns_wide).clamp(40, 160);
    let title = |t: &str| println!("\n  {t}\n");
    let node = opt(args, "--node").unwrap_or(NODE);
    let what = args.iter().find(|a| !a.starts_with("--") && Some(a.as_str()) != opt(args, "--node") && Some(a.as_str()) != opt(args, "--width") && Some(a.as_str()) != opt(args, "--title") && Some(a.as_str()) != opt(args, "--as")).map(String::as_str).unwrap_or("");
    match what {
        "blocks" => {
            let Some(top) = node_height(node) else { println!("  No node answered at {node}."); return 1 };
            let days: u64 = opt(args, "--days").and_then(|d| d.parse().ok()).unwrap_or(14).clamp(2, 60);
            let Some((now_t, _)) = block(node, top.saturating_sub(5)) else { println!("  The node didn't answer about its blocks."); return 1 };
            let mut samples = vec![(top.saturating_sub(5), now_t)];
            // walk back about six hours at a time, measuring the pace as we go
            let (mut h, mut t, mut per_s) = (top.saturating_sub(5), now_t, 3.0f64);
            let want = now_t.saturating_sub((days + 1) * 86_400);
            for _ in 0..(days * 5 + 10) {
                let step = ((6.0 * 3600.0 * per_s) as u64).max(1);
                let Some(nh) = h.checked_sub(step) else { break };
                let Some((nt, _)) = block(node, nh) else { h = nh; continue };
                samples.push((nh, nt));
                if t > nt { per_s = ((h - nh) as f64 / (t - nt) as f64).clamp(0.05, 50.0); }
                h = nh; t = nt;
                if t <= want { break; }
            }
            let mut p = pace(&samples);
            if p.len() > days as usize { p = p.split_off(p.len() - days as usize); }
            if p.is_empty() { println!("  Not enough blocks to draw."); return 1; }
            title("Blocks made each second, day by day");
            for l in draw::columns(&day_names(&p), 8, wide, None, colour) { println!("{l}"); }
            let (hi, lo) = (p.iter().fold(p[0], |a, b| if b.1 > a.1 { *b } else { a }), p.iter().fold(p[0], |a, b| if b.1 < a.1 { *b } else { a }));
            println!("\n  Most: {} on {}. Least: {} on {}. The chain is {} blocks long.", draw::number(hi.1), day_name(hi.0, true), draw::number(lo.1), day_name(lo.0, true), draw::number(top as f64));
            0
        }
        "chain" => {
            let Some(top) = node_height(node) else { println!("  No node answered at {node}."); return 1 };
            let n = ((wide - 8) / 12).clamp(3, 8) as u64;
            let got: Vec<(u64, u64, u64)> = (0..=n).rev().filter_map(|k| { let h = top.saturating_sub(k + 2); block(node, h).map(|(t, c)| (h, t, c)) }).collect();
            if got.len() < 2 { println!("  The node didn't answer about its blocks."); return 1; }
            let b: Vec<(String, String, String)> = got.windows(2).map(|w| (format!("…{:03}", w[1].0 % 1000), w[1].2.to_string(), format!("{} s", w[1].1.saturating_sub(w[0].1)))).collect();
            title("The newest blocks. Inside each: how many miners' rewards it carries");
            for l in draw::chain(&b, colour) { println!("{l}"); }
            0
        }
        "pieces" | "waterfall" => {
            let Some(last) = pulse::read_last() else { println!("  No build to draw yet."); return 1 };
            let (all, total) = pieces_of(&last.inv);
            if all.is_empty() { println!("  The last build had nothing to make."); return 1; }
            title(&format!("Who worked when, making {}", if last.package == "<workspace>" { "everything" } else { &last.package }));
            for l in draw::waterfall(&slowest(all, 14), total, wide, &short_length, colour) { println!("{l}"); }
            0
        }
        "work" => {
            let d = work_by_day();
            if d.is_empty() { println!("  No builds to draw yet."); return 1; }
            title("How hard the computer worked on building, in minutes a day");
            for l in draw::columns(&day_names(&d), 8, wide, None, colour) { println!("{l}"); }
            0
        }
        "days" => {
            let d = work_by_day();
            if d.is_empty() { println!("  No builds to draw yet."); return 1; }
            title("The days you have built something. Darker is more");
            let vals: Vec<f64> = d.iter().map(|x| x.1).collect();
            for l in draw::calendar(&vals, ((d[0].0 + 3) % 7) as usize, colour) { println!("{l}"); }
            0
        }
        "slowest" => {
            let mut per: Vec<(String, u64, u64)> = Vec::new();
            let (y, m, d) = pulse::civil_date(now_unix());
            for back in 0..7u64 {
                let (y, m, d) = if back == 0 { (y, m, d) } else { pulse::civil_date(now_unix() - back * 86_400) };
                for l in std::fs::read_to_string(pulse::pulse_dir().join(format!("units-{y:04}-{m:02}-{d:02}.jsonl"))).unwrap_or_default().lines() {
                    let Ok(u) = serde_json::from_str::<UnitSample>(l) else { continue };
                    if !u.local { continue; }
                    match per.iter_mut().find(|x| x.0 == u.pkg) { Some(x) => { x.1 += u.cpu_ms; x.2 += 1 } None => per.push((u.pkg, u.cpu_ms, 1)) }
                }
            }
            per.sort_by_key(|x| std::cmp::Reverse(x.1));
            if per.is_empty() { println!("  No builds to draw yet."); return 1; }
            title("What has cost the most building time this week");
            let rows: Vec<(String, f64, String)> = per.iter().take(12).map(|(n, ms, k)| (n.clone(), *ms as f64, format!("{}, {}", short_length(*ms), times(*k as usize)))).collect();
            for l in draw::bars(&rows, wide, colour) { println!("{l}"); }
            0
        }
        "-" => {
            let mut t = String::new();
            let _ = std::io::stdin().read_to_string(&mut t);
            let rows = rows_from(&t);
            if rows.is_empty() { println!("  Nothing to draw. Give lines like:  apples, 12"); return 1; }
            if let Some(x) = opt(args, "--title") { title(x); }
            match opt(args, "--as").unwrap_or("columns") {
                "bars" => for l in draw::bars(&rows.iter().map(|(n, v)| (n.clone(), *v, draw::number(*v))).collect::<Vec<_>>(), wide, colour) { println!("{l}"); },
                "spark" => println!("  {}", draw::spark(&rows.iter().map(|x| x.1).collect::<Vec<_>>())),
                _ => for l in draw::columns(&rows, 8, wide, None, colour) { println!("{l}"); },
            }
            0
        }
        _ => {
            println!("Flux can draw:\n");
            for (c, w) in [("blocks", "how fast the chain has grown, day by day"), ("chain", "the newest blocks, as blocks"), ("pieces", "who worked when, in the last build"), ("slowest", "what costs the most building time"), ("work", "how hard the computer has worked, day by day"), ("days", "a calendar of the days you built something"), ("-", "your own numbers: give it lines like  apples, 12")] { println!("  fluxc draw {c:<9} {w}"); }
            0
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn v(s: &[&str]) -> Vec<String> { s.iter().map(|x| x.to_string()).collect() }

    #[test]
    fn it_speaks_to_people_and_steps_aside_for_programs() {
        assert!(typed_by_someone(&[v(&["-bash"])]));
        assert!(typed_by_someone(&[v(&["/bin/bash"])]));
        assert!(typed_by_someone(&[v(&["/bin/bash", "-c", "cd x && fluxc build"])]), "Claude Code's own shell");
        assert!(typed_by_someone(&[v(&["timeout", "60", "fluxc", "test"]), v(&["/bin/bash", "-c", "timeout 60 fluxc test"])]));
        assert!(!typed_by_someone(&[v(&["bash", "release.sh", "go"]), v(&["/bin/bash", "-c", "bash release.sh go"])]), "a script");
        assert!(!typed_by_someone(&[v(&["bash", "-eu", "release.sh"])]), "a script with options");
        assert!(!typed_by_someone(&[v(&["/x/fluxc", "mcp"])]));
        assert!(!typed_by_someone(&[v(&["make", "all"])]));
        assert!(!typed_by_someone(&[]));
    }

    fn mem(ts: u64, ok: bool, ms: u64, made: u32) -> Memory { Memory { ts, what: "build".into(), target: "a".into(), ok, ms, made, ..Default::default() } }

    #[test]
    fn usual_is_the_middle_and_needs_two() {
        let now = mem(0, true, 0, 0);
        assert_eq!(usual(&[mem(1, true, 9000, 3)], &now), None);
        assert_eq!(usual(&[mem(1, true, 9000, 3), mem(2, true, 100, 0), mem(3, false, 1, 1), mem(4, true, 30_000, 3), mem(5, true, 10_000, 3)], &now), Some(10_000));
    }

    #[test]
    fn it_notices_when_something_broken_works_again() {
        let h = [mem(100, true, 1, 1), mem(200, false, 1, 1), mem(300, false, 1, 1)];
        assert_eq!(moment(&h, &mem(440, true, 1, 1)).broken_for_ms, Some(240_000));
        assert_eq!(moment(&h, &mem(440, false, 1, 1)).broken_for_ms, None);
        assert_eq!(moment(&h[..1], &mem(440, true, 1, 1)).broken_for_ms, None);
        assert_eq!(moment(&h[..1], &mem(440, true, 1, 1)).streak, 2);
    }

    #[test]
    fn lines_are_cut_at_newlines_and_carriage_returns_even_across_chunks() {
        let (mut l, mut got) = (Lines::new(), vec![]);
        for c in ["abc\rde", "f\ngh", "æ"] { l.feed(c.as_bytes(), &mut |s| got.push(s.to_string())); }
        l.end(&mut |s| got.push(s.to_string()));
        assert_eq!(got, vec!["abc", "def", "ghæ"]);
    }

    #[test]
    fn your_own_numbers_are_read_however_they_are_written() {
        assert_eq!(rows_from("day,blocks\n1 Dec, 3.9\n2 Dec\t2.4\n\napples 12\npears;7%\n"), vec![("1 Dec".into(), 3.9), ("2 Dec".into(), 2.4), ("apples".into(), 12.0), ("pears".into(), 7.0)]);
    }

    #[test]
    fn the_pace_of_a_chain() {
        // two blocks a second for three days, then one
        let s: Vec<(u64, u64)> = (0..=40).map(|i| { let t = i * 3 * 3600; (if t <= 259_200 { t * 2 } else { 518_400 + (t - 259_200) }, t) }).collect();
        let p = pace(&s);
        assert!((p[0].1 - 2.0).abs() < 1e-6 && (p.last().unwrap().1 - 1.0).abs() < 1e-6, "{p:?}");
        assert!(pace(&[(1, 1)]).is_empty());
    }

    #[test]
    fn looking_back_tells_the_truth() {
        let now = 1_796_900_000;
        assert!(look_back(&[], now)[0].contains("Nothing built yet"));
        let l = look_back(&[mem(now - 60, true, 5000, 1), mem(now - 30, false, 5000, 1), mem(now - 90 * 86_400, false, 9, 1)], now);
        assert!(l[0].contains("twice") && l[0].contains("1 went well, 1 needed a fix"), "{l:?}");
        assert!(l[2].contains("10 seconds"), "{l:?}");
    }

    #[test]
    fn the_free_edition_gets_one_show_a_day_and_certified_gets_all_of_it() {
        assert_eq!(share_for(false, Some(10), 10), Share::All);
        assert_eq!(share_for(true, None, 10), Share::Taste);
        assert_eq!(share_for(true, Some(9), 10), Share::Taste);
        assert_eq!(share_for(true, Some(10), 10), Share::Glimpse);
    }

    #[test]
    fn nothing_is_sold_to_someone_whose_build_just_failed() {
        assert_eq!(glimpse(false, "a", 60_000, &Moment { broken_for_ms: Some(1), streak: 0 }, &[1.0; 9]), None);
        assert!(glimpse(true, "a", 9_000, &Moment { broken_for_ms: Some(240_000), streak: 1 }, &[]).unwrap().contains("works again"));
        assert_eq!(glimpse(true, "a", 900, &Moment::default(), &[]), None);
        let g = glimpse(true, "sigil-top", 9_000, &Moment::default(), &[1.0, 2.0, 4.0, 2.0]).unwrap();
        assert!(g.contains("sigil-top is ready") && g.contains('█'), "{g}");
        assert!(!g.contains("http"), "a glimpse is not an advert");
    }

    #[test]
    fn special_formats_are_left_alone() {
        for a in [&["--message-format=json"][..], &["-v"], &["--", "--list"], &["-q"]] { assert_eq!(mode("test", &v(a)), Mode::Raw); }
        assert_eq!(mode("run", &[]), Mode::Raw);
        assert_eq!(number_after("{\"a\":1,\"timestamp\":1796892831,\"x", "timestamp"), Some(1796892831));
    }
}
