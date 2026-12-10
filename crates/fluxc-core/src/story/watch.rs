//! The read-along's eyes and voice: understand what cargo prints, keep a small picture of the build, and say it nicely.
//! Nothing in here touches a file or starts a program, so all of it can be tested.

use super::words;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind { Build, Check, Test }

impl Kind {
    pub fn from_cmd(cmd: &str) -> Option<Kind> {
        Some(match cmd { "build" | "self" => Kind::Build, "check" => Kind::Check, "test" => Kind::Test, _ => return None })
    }
    fn doing(self) -> &'static str { match self { Kind::Build => "Building", Kind::Check => "Checking", Kind::Test => "Testing" } }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Phase { Starting, Fetching, Waiting, Making, Trying }

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Problem { pub code: Option<String>, pub message: String, pub file: Option<String>, pub line: Option<u32>, /// (what was needed, what it got), when Rust says so
    pub kinds: Option<(String, String)> }

#[derive(Clone, Debug)]
pub struct View {
    pub kind: Kind,
    pub target: String,
    pub usual_ms: Option<u64>,
    pub phase: Phase,
    pub done: u32,
    pub total: u32,
    pub now: Vec<String>,
    pub made: u32,
    /// Pieces that were already there, worked out after the build from what really ran.
    pub already: u32,
    /// Were there as many small remarks last time? Then they aren't news.
    pub old_remarks: bool,
    pub remarks: u32,
    pub problems: Vec<Problem>,
    pub passed: u32,
    pub failed: u32,
    pub skipped: u32,
    pub failed_names: Vec<String>,
    pub saw_tests: bool,
    pub tests_failed_note: bool,
    told: Vec<String>,
}

impl View {
    pub fn new(kind: Kind, target: &str, usual_ms: Option<u64>) -> View {
        View { kind, target: target.into(), usual_ms, phase: Phase::Starting, done: 0, total: 0, now: vec![], made: 0, already: 0, old_remarks: false, remarks: 0,
            problems: vec![], passed: 0, failed: 0, skipped: 0, failed_names: vec![], saw_tests: false, tests_failed_note: false, told: vec![] }
    }
}

/// What to do with a line cargo or a test printed.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Verdict { Swallow, Show }

/// Reads cargo's stderr. Keeps track of whether we are inside a warning or an error, since those run over many lines.
#[derive(Default)]
pub struct CargoReader { block: Block }

#[derive(Default, Clone, Copy, PartialEq)]
enum Block { #[default] None, Remark, Error }

pub fn strip_ansi(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut it = s.chars().peekable();
    while let Some(c) = it.next() {
        if c == '\u{1b}' {
            if it.peek() == Some(&'[') {
                it.next();
                for d in it.by_ref() { if d.is_ascii_alphabetic() { break; } }
            }
        } else { out.push(c); }
    }
    out
}

/// "serde_core(build.rs)" -> "serde_core"
fn bare(unit: &str) -> &str { unit.split('(').next().unwrap_or(unit).trim() }

/// cargo calls a program's own tests `fluxc_core`; people know it as fluxc-core.
fn known_as(n: &str) -> String { let d = n.replace('_', "-"); if words::piece(n).is_none() && words::piece(&d).is_some() { d } else { n.to_string() } }

/// "… expected `u32`, found `&str`" -> (u32, &str)
fn wanted_and_got(t: &str) -> Option<(String, String)> {
    let r = t.split_once("expected `")?.1;
    let (want, r) = r.split_once('`')?;
    let got = r.trim_start().strip_prefix(", found")?.split('`').nth(1)?;
    Some((want.to_string(), got.to_string()))
}

impl CargoReader {
    pub fn line(&mut self, raw: &str, v: &mut View) -> Verdict {
        let l = strip_ansi(raw);
        let t = l.trim_start();
        let word = t.split_whitespace().next().unwrap_or("");
        let indent = l.len() - t.len();
        // Cargo's own status words are right-aligned so that they end at column 12.
        let status = indent + word.len() == 12;

        if status && word == "Building" && t.contains('[') {
            if let Some(rest) = t.rsplit_once(']').map(|x| x.1.trim()) {
                let (count, units) = rest.split_once(':').unwrap_or((rest, ""));
                if let Some((d, m)) = count.trim().split_once('/') {
                    if let (Ok(d), Ok(m)) = (d.trim().parse(), m.trim().parse()) {
                        v.done = d; v.total = m;
                        v.phase = Phase::Making;
                        v.now = units.split(',').map(|u| known_as(bare(u).trim_end_matches('…').trim())).filter(|u| !u.is_empty()).collect();
                    }
                }
            }
            return Verdict::Swallow;
        }
        if status && word == "Fetch" && t.contains('[') { return Verdict::Swallow; } // another of cargo's bars
        if status {
            let known = match word {
                "Compiling" | "Checking" | "Documenting" => {
                    v.made += 1; v.phase = Phase::Making;
                    if v.total == 0 { if let Some(n) = t.split_whitespace().nth(1) { v.now = vec![n.to_string()]; } }
                    true
                }
                "Downloading" | "Downloaded" => { v.phase = Phase::Fetching; true }
                "Updating" | "Locking" | "Adding" | "Unpacking" => true,
                "Blocking" => { v.phase = Phase::Waiting; true }
                "Finished" | "Fresh" | "Dirty" | "Removing" | "Replacing" | "Executable" => true,
                "Running" | "Doc-tests" => { if v.kind == Kind::Test { v.phase = Phase::Trying; } true }
                _ => false,
            };
            if known { self.block = Block::None; return Verdict::Swallow; }
        }
        // Flux's own notes to itself about its store of finished pieces
        if t.starts_with("FLUXCACHE ") { return Verdict::Swallow; }
        if t.is_empty() {
            let was = self.block;
            self.block = Block::None;
            return if was == Block::Error { Verdict::Show } else { Verdict::Swallow };
        }
        if indent == 0 && (t.starts_with("warning:") || t.starts_with("warning[")) {
            self.block = Block::Remark;
            // "`x` generated 3 warnings" is cargo's own count of them
            if let Some(n) = t.split(" generated ").nth(1).and_then(|x| x.split_whitespace().next()).and_then(|x| x.parse::<u32>().ok()) {
                v.remarks += n;
            }
            return Verdict::Swallow;
        }
        if indent == 0 && (t.starts_with("error:") || t.starts_with("error[")) {
            self.block = Block::Error;
            if t.starts_with("error: test failed") || (t.starts_with("error: ") && t.contains(" target") && t.contains("failed")) {
                v.tests_failed_note = true;
            } else if !(t.contains("could not compile") || t.contains("aborting due to") || t.contains("build failed")) {
                let code = t.strip_prefix("error[").and_then(|x| x.split(']').next()).map(str::to_string);
                let message = t.split_once(": ").map(|x| x.1).unwrap_or(t).to_string();
                v.problems.push(Problem { code, message, ..Default::default() });
            }
            return Verdict::Show;
        }
        match self.block {
            Block::Remark => Verdict::Swallow,
            Block::Error => {
                if let Some(place) = t.strip_prefix("--> ") {
                    if let Some(p) = v.problems.last_mut() {
                        if p.file.is_none() {
                            let mut it = place.trim().rsplitn(3, ':');
                            let (_col, line, file) = (it.next(), it.next(), it.next());
                            p.file = file.map(str::to_string);
                            p.line = line.and_then(|x| x.parse().ok());
                        }
                    }
                }
                if let Some((want, got)) = wanted_and_got(t) {
                    if let Some(p) = v.problems.last_mut() { p.kinds.get_or_insert((want, got)); }
                }
                Verdict::Show
            }
            Block::None => Verdict::Show,
        }
    }
}

/// Reads what the tests print.
pub struct TestReader { hid_last: bool }
impl Default for TestReader { fn default() -> Self { TestReader { hid_last: true } } }

impl TestReader {
    pub fn line(&mut self, raw: &str, v: &mut View) -> Verdict {
        let l = strip_ansi(raw);
        let verdict = self.judge(l.trim_end(), v);
        self.hid_last = verdict == Verdict::Swallow || l.starts_with("test result");
        verdict
    }
    fn judge(&mut self, l: &str, v: &mut View) -> Verdict {
        if l.is_empty() { return if self.hid_last { Verdict::Swallow } else { Verdict::Show }; }
        if let Some(r) = l.strip_prefix("running ") {
            if r.ends_with(" tests") || r.ends_with(" test") { v.phase = Phase::Trying; v.saw_tests = true; return Verdict::Swallow; }
        }
        if let Some(r) = l.strip_prefix("test result: ") {
            let num = |what: &str| r.split([';', '.']).find_map(|p| p.trim().strip_suffix(what).and_then(|n| n.trim().parse::<u32>().ok())).unwrap_or(0);
            let (p, f, i) = (num("passed"), num("failed"), num("ignored"));
            v.saw_tests = true;
            v.passed += p; v.failed += f; v.skipped += i;
            return if p + f + i > 0 { Verdict::Show } else { Verdict::Swallow };
        }
        if let Some(r) = l.strip_prefix("test ") {
            if let Some((name, how)) = r.rsplit_once(" ... ") {
                if how == "ok" || how.starts_with("ignored") { return Verdict::Swallow; }
                if how == "FAILED" { v.failed_names.push(name.trim().to_string()); return Verdict::Show; }
            }
        }
        Verdict::Show
    }
}

// ── saying it ───────────────────────────────────────────────────────────────────────────

pub fn length(ms: u64) -> String {
    let s = (ms + 500) / 1000;
    let unit = |n: u64, w: &str| format!("{n} {w}{}", if n == 1 { "" } else { "s" });
    match s {
        0 | 1 => "a second".into(),
        2..=89 => unit(s, "second"),
        90..=3599 => { let (m, r) = (s / 60, s % 60); if m >= 5 || r < 5 { unit((s + 30) / 60, "minute") } else { format!("{} and {}", unit(m, "minute"), unit(r, "second")) } }
        _ => { let (h, m) = (s / 3600, (s % 3600) / 60); if m == 0 { unit(h, "hour") } else { format!("{} and {}", unit(h, "hour"), unit(m, "minute")) } }
    }
}

/// A length a person would say out loud: "about 40 seconds".
pub fn about(ms: u64) -> String {
    let s = (ms + 500) / 1000;
    let r = match s { 0..=2 => return "a couple of seconds".into(), 3..=19 => s, 20..=89 => (s + 2) / 5 * 5, _ => return format!("about {}", length(ms / 60_000 * 60_000 + if ms % 60_000 >= 30_000 { 60_000 } else { 0 })) };
    format!("about {r} seconds")
}

fn name_it(target: &str) -> String {
    match words::piece(target) {
        Some(w) if w.starts_with("is ") => format!("{target}, {}", &w[3..]),
        _ => target.to_string(),
    }
}

pub fn opening(v: &View) -> String {
    let mut s = format!("🌱 {} {}.", v.kind.doing(), name_it(&v.target));
    if let Some(u) = v.usual_ms { s.push_str(&format!(" It usually takes {}.", about(u))); }
    s
}

/// One sentence about a piece being made now, preferring one we haven't talked about yet.
pub fn right_now(v: &mut View) -> Option<String> {
    let pick = v.now.iter().find(|n| words::piece(n).is_some() && !v.told.contains(n))
        .or_else(|| v.now.iter().find(|n| !v.told.contains(n)))
        .or_else(|| v.now.first())?.clone();
    let again = v.told.contains(&pick);
    if !again { v.told.push(pick.clone()); }
    let w = words::piece(&pick);
    Some(match (again, w) {
        (true, _) => format!("Still on {pick}. It's a big one."),
        (false, Some(w)) => format!("Right now: {pick}, which {w}."),
        (false, None) => format!("Right now: {pick}."),
    })
}

/// A line for people who read along as plain text (Claude Code, a log). Nothing to say gives nothing.
pub fn progress(v: &mut View, elapsed_ms: u64) -> Option<String> {
    Some(match v.phase {
        Phase::Starting => "Reading through the whole program first.".into(),
        Phase::Fetching => "Fetching a few pieces from the internet.".into(),
        Phase::Waiting => "Waiting for another build on this machine to finish. Flux goes next.".into(),
        Phase::Trying => if v.passed > 0 { format!("Everything is made. Trying it out now: {} tests passed so far.", v.passed) } else { "Everything is made. Trying it out now.".into() },
        Phase::Making => {
            let mut s = if v.total > 1 { format!("{} of {} pieces done.", v.done, v.total) } else { String::new() };
            if let Some(u) = v.usual_ms {
                if elapsed_ms + 4000 < u { s.push_str(&format!(" {} left.", capital(&about(u - elapsed_ms)))); }
                else if elapsed_ms > u * 2 && elapsed_ms > 20_000 { s.push_str(" Taking longer than usual today."); }
            }
            if let Some(r) = right_now(v) { if !s.is_empty() { s.push(' '); } s.push_str(&r); }
            if s.is_empty() { return None; }
            s.trim().to_string()
        }
    })
}

pub fn capital(s: &str) -> String {
    let mut c = s.chars();
    c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
}

/// What the history says about the moment this build ended.
#[derive(Default, Clone, Debug)]
pub struct Moment { pub broken_for_ms: Option<u64>, pub streak: u32 }

/// The last words. `slower` is a piece that has become heavier to make: (name, computing it used to cost, costs now).
pub fn ending(v: &View, ok: bool, took_ms: u64, m: &Moment, slower: Option<(String, u64, u64)>) -> Vec<String> {
    let mut out = Vec::new();
    let took = if took_ms >= 1500 { format!(" It took {}.", length(took_ms)) } else { String::new() };
    if !ok { return trouble(v); }
    let tests = v.passed + v.failed;
    let mut first = if v.kind == Kind::Test {
        match (tests, v.skipped) {
            (0, 0) => "🌱 There were no tests to try here.".to_string(),
            (0, s) => format!("🌱 Nothing was tried: {} skipped on purpose.", if s == 1 { "the one test was".into() } else { format!("all {s} tests were") }),
            (1, _) => format!("🌸 The test passed.{took}"),
            (2, _) => format!("🌸 Both tests passed.{took}"),
            (n, _) => format!("🌸 All {n} tests passed.{took}"),
        }
    } else if v.made == 0 {
        "🌸 Nothing had changed, so there was nothing to make. It's ready.".to_string()
    } else if v.kind == Kind::Check {
        format!("🌸 {} looks fine.{took}", capital_name(&v.target))
    } else {
        format!("🌸 {} is ready.{took}", capital_name(&v.target))
    };
    if v.kind == Kind::Test && tests > 0 && v.skipped > 0 {
        first.push_str(&format!(" {} skipped on purpose.", if v.skipped == 1 { "One was".into() } else { format!("{} were", v.skipped) }));
    }
    out.push(first);
    let mut second = Vec::new();
    if let Some(b) = m.broken_for_ms { second.push(format!("It was broken {} ago, and now it works.", length(b))); }
    else if m.streak >= 5 && m.streak % 5 == 0 { second.push(format!("That's {} in a row.", m.streak)); }
    if v.made > 0 && v.already > 0 && v.total >= 10 && v.kind != Kind::Test {
        second.push(format!("{} of its {} pieces were already made, so Flux only had to make {}.", v.already, v.total, v.total.saturating_sub(v.already)));
    }
    if v.remarks > 0 && !v.old_remarks {
        second.push(format!("Rust left {} (nothing broken): fluxc story log", if v.remarks == 1 { "one small remark".into() } else { format!("{} small remarks", v.remarks) }));
    }
    if !second.is_empty() { out.push(format!("   {}", second.join(" "))); }
    if let Some((n, was, is)) = slower {
        let x = is as f64 / was.max(1) as f64;
        let much = if x >= 2.8 { format!("{x:.0} times as heavy") } else if x >= 1.8 { "twice as heavy".into() } else { format!("{:.0}% heavier", (x - 1.0) * 100.0) };
        out.push(format!("   🐢 One thing to know: {n} has become {much} to make than it used to be.").replace(" heavy to make than it used to be", " heavy to make as it used to be"));
    }
    out
}

fn capital_name(t: &str) -> String { if t == "everything" { "Everything".into() } else { t.to_string() } }

fn short_file(f: &str) -> String {
    let parts: Vec<&str> = f.split('/').collect();
    match parts.as_slice() { [.., d, n] if *n == "mod.rs" || *n == "lib.rs" || *n == "main.rs" => format!("{d}/{n}"), [.., n] => n.to_string(), _ => f.to_string() }
}

fn trouble(v: &View) -> Vec<String> {
    let mut out = Vec::new();
    if let Some(p) = v.problems.first() {
        let n = v.problems.len();
        let place = p.file.as_ref().map(|f| format!(" in {}{}", short_file(f), p.line.map(|l| format!(", line {l}")).unwrap_or_default())).unwrap_or_default();
        out.push(if n == 1 { format!("🔧 Not yet. There's one thing to fix{place}.") } else { format!("🔧 Not yet. There are {n} things to fix. The first is{}.", if place.is_empty() { " just above".into() } else { place }) });
        let kinds = p.kinds.as_ref().and_then(|(a, b)| Some((words::kind_of_thing(a)?, words::kind_of_thing(b)?))).filter(|(a, b)| a != b);
        if let Some((a, b)) = kinds { out.push(format!("   In plain words: it needs {a} there, and it was given {b}.")); }
        else if let Some(w) = words::trouble(p.code.as_deref(), &p.message) { out.push(format!("   In plain words: {w}.")); }
        return out;
    }
    if v.failed > 0 || v.tests_failed_note {
        let all = v.passed + v.failed;
        let names: Vec<String> = v.failed_names.iter().take(3).map(|n| n.rsplit("::").next().unwrap_or(n).replace('_', " ")).map(|n| format!("“{n}”")).collect();
        let mut s = match (v.failed, all) { (0, _) => "🔧 A test stopped before it could finish.".to_string(), (1, 1) => "🔧 The test didn't pass".to_string(), (f, a) => format!("🔧 {f} of {a} tests didn't pass") };
        if v.failed > 0 {
            if names.is_empty() { s.push('.'); } else { s.push_str(&format!(": {}{}.", names.join(", "), if v.failed_names.len() > 3 { ", and more" } else { "" })); }
        }
        out.push(s);
        if v.passed > 0 { out.push(format!("   The other {} are fine.", v.passed)); }
        return out;
    }
    out.push("🔧 It stopped before it was finished. The reason is just above.".into());
    out
}

/// The growing garden, for a real terminal. `width` is how many flowers fit.
pub fn garden(done: u32, total: u32, width: usize, colour: bool) -> String {
    let grown = if total == 0 { 0 } else { ((done as u64 * width as u64) / total as u64) as usize }.min(width);
    let mut s = String::new();
    for i in 0..width {
        let (c, rgb) = if i < grown { ('✿', [(244, 143, 177), (255, 183, 77), (129, 199, 132), (149, 117, 205)][i % 4]) }
            else if i == grown && total > 0 && done < total { ('❀', (255, 255, 255)) } else { ('·', (90, 90, 90)) };
        if colour { s.push_str(&format!("\x1b[38;2;{};{};{}m{c}", rgb.0, rgb.1, rgb.2)); } else { s.push(c); }
    }
    if colour { s.push_str("\x1b[0m"); }
    s
}

/// The whole garden in flower, with a light passing over flower number `lit`.
pub fn garden_lit(width: usize, lit: Option<usize>, colour: bool) -> String {
    const FLOWERS: [(u8, u8, u8); 4] = [(244, 143, 177), (255, 183, 77), (129, 199, 132), (149, 117, 205)];
    let mut s = String::new();
    for i in 0..width {
        let far = lit.map(|l| l.abs_diff(i)).unwrap_or(99);
        let (c, rgb) = match far { 0 | 1 => ('❀', (255, 255, 255)), 2 => ('✿', (255, 240, 200)), _ => ('✿', FLOWERS[i % 4]) };
        if colour { s.push_str(&format!("\x1b[38;2;{};{};{}m{c}", rgb.0, rgb.1, rgb.2)); } else { s.push(c); }
    }
    if colour { s.push_str("\x1b[0m"); }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    fn feed(lines: &str, kind: Kind) -> (View, Vec<String>) {
        let mut v = View::new(kind, "sigil-top", None);
        let mut r = CargoReader::default();
        let mut shown = vec![];
        for l in lines.split(['\n', '\r']) { if r.line(l, &mut v) == Verdict::Show { shown.push(l.to_string()); } }
        (v, shown)
    }

    const NORMAL: &str = "       Fetch [=====>     ] 0 complete; 0 pending\rFLUXCACHE APPLYFAIL build_script_build key=e23 blobs=true\n     Locking 11 packages to latest compatible versions\n   Compiling serde v1.0.229\n    Building [===>    ] 4/24: serde(build.rs), proc-macro2(build.rs), ring,…\r    Building [=====> ] 23/24: toy-garden(bin)      \rwarning: function `unused` is never used\n --> src/main.rs:3:4\n  |\n3 | fn unused() {}\n  |    ^^^^^^\n  = note: `#[warn(dead_code)]` on by default\n\nwarning: `toy-garden` (bin \"toy-garden\") generated 1 warning\n    Finished `dev` profile [unoptimized + debuginfo] target(s) in 7.62s\n";

    #[test]
    fn a_normal_build_hides_cargos_chatter_and_counts_it() {
        let (v, shown) = feed(NORMAL, Kind::Build);
        assert!(shown.is_empty(), "{shown:?}");
        assert_eq!((v.done, v.total, v.made, v.remarks), (23, 24, 1, 1));
        assert_eq!(v.now, vec!["toy-garden"]);
    }

    const BROKEN: &str = "   Compiling toy v0.1.0 (/x)\nwarning: unused variable: `a`\n --> src/main.rs:1:1\n  |\n\nerror[E0308]: mismatched types\n  --> src/wallet/mod.rs:42:17\n   |\n42 |     let x: u32 = \"hi\";\n   |                  ^^^^ expected `u32`, found `&str`\n\nerror[E0425]: cannot find value `y` in this scope\n  --> src/main.rs:9:5\n\nSome errors have detailed explanations: E0308, E0425.\nFor more information about an error, try `rustc --explain E0308`.\nwarning: `toy` (bin \"toy\") generated 1 warning\nerror: could not compile `toy` (bin \"toy\") due to 2 previous errors; 1 warning emitted\n";

    #[test]
    fn every_word_of_an_error_is_shown_and_none_of_the_warnings() {
        let (v, shown) = feed(BROKEN, Kind::Build);
        let s = shown.join("\n");
        for must in ["error[E0308]: mismatched types", "src/wallet/mod.rs:42:17", "expected `u32`, found `&str`", "error[E0425]", "src/main.rs:9:5", "rustc --explain E0308", "could not compile"] {
            assert!(s.contains(must), "lost: {must}\n{s}");
        }
        assert!(!s.contains("unused variable"), "{s}");
        assert_eq!(v.problems.len(), 2);
        assert_eq!(v.problems[0].file.as_deref(), Some("src/wallet/mod.rs"));
        assert_eq!(v.problems[0].line, Some(42));
        let e = ending(&v, false, 4000, &Moment::default(), None);
        assert!(e[0].contains("2 things to fix") && e[0].contains("wallet/mod.rs, line 42"), "{e:?}");
        assert_eq!(e[1], "   In plain words: it needs a whole number there, and it was given text.");
    }

    #[test]
    fn kinds_it_does_not_know_are_never_made_up() {
        let (v, _) = feed("error[E0308]: mismatched types\n --> src/a.rs:1:1\n  |  ^^^ expected `Wallet`, found `Coin`\n", Kind::Build);
        assert!(ending(&v, false, 1, &Moment::default(), None)[1].contains("two parts don't agree"));
        assert_eq!(wanted_and_got("expected `Option<u32>`, found `bool`"), Some(("Option<u32>".into(), "bool".into())));
        assert_eq!(wanted_and_got("expected one of `,` or `}`"), None);
        assert_eq!(wanted_and_got("expected `u32`, found integer"), None);
        assert_eq!(words::kind_of_thing("std::string::String"), Some("text"));
    }

    #[test]
    fn colour_codes_do_not_confuse_it() {
        let (v, shown) = feed("\x1b[1m\x1b[38;5;9merror[E0382]\x1b[0m\x1b[1m: borrow of moved value: `f`\x1b[0m\n \x1b[38;5;12m--> \x1b[0msrc/a.rs:7:3\n", Kind::Check);
        assert_eq!(v.problems[0].code.as_deref(), Some("E0382"));
        assert_eq!(v.problems[0].line, Some(7));
        assert_eq!(shown.iter().filter(|l| !l.is_empty()).count(), 2);
        let (v, shown) = feed("\x1b[1m\x1b[92m   Compiling\x1b[0m libc v0.2\n", Kind::Check);
        assert!(shown.is_empty() && v.made == 1);
    }

    #[test]
    fn unknown_lines_are_never_hidden() {
        let odd = "collect2: ld returned 1 exit status\nCaused by:\n  could not read /x\n thread 'main' panicked at src/a.rs\n";
        assert_eq!(feed(odd, Kind::Build).1.len(), 4);
    }

    fn tests(out: &str) -> (View, Vec<String>) {
        let mut v = View::new(Kind::Test, "fluxc-core", None);
        let mut r = TestReader::default();
        let mut shown = vec![];
        for l in out.lines() { if r.line(l, &mut v) == Verdict::Show { shown.push(l.to_string()); } }
        (v, shown)
    }

    #[test]
    fn passing_tests_become_one_sentence_and_the_result_line_stays() {
        let (v, shown) = tests("\nrunning 3 tests\ntest a ... ok\ntest b::c ... ok\ntest d ... ignored\n\ntest result: ok. 2 passed; 0 failed; 1 ignored; 0 measured; 4 filtered out; finished in 0.00s\n\n\nrunning 0 tests\n\ntest result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s\n\n");
        assert_eq!((v.passed, v.failed, v.skipped), (2, 0, 1));
        assert_eq!(shown.iter().filter(|l| l.starts_with("test result")).count(), 1, "{shown:?}");
        assert!(!shown.iter().any(|l| l.contains("... ok")));
        assert_eq!(ending(&v, true, 500, &Moment::default(), None)[0], "🌸 Both tests passed. One was skipped on purpose.");
    }

    #[test]
    fn a_failing_test_keeps_everything_it_said() {
        let out = "running 2 tests\ntest money::adds_up ... FAILED\ntest b ... ok\n\nfailures:\n\n---- money::adds_up stdout ----\nthread 'money::adds_up' panicked at src/lib.rs:5:9:\nassertion `left == right` failed\n  left: 1\n right: 2\n\n\nfailures:\n    money::adds_up\n\ntest result: FAILED. 1 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s\n";
        let (mut v, shown) = tests(out);
        let s = shown.join("\n");
        for must in ["test money::adds_up ... FAILED", "left: 1", "right: 2", "panicked at src/lib.rs:5:9", "test result: FAILED"] { assert!(s.contains(must), "lost {must}"); }
        v.tests_failed_note = true;
        let e = ending(&v, false, 500, &Moment::default(), None);
        assert_eq!(e[0], "🔧 1 of 2 tests didn't pass: “adds up”.");
    }

    #[test]
    fn no_tests_is_said_out_loud_never_celebrated() {
        let (v, _) = tests("running 0 tests\n\ntest result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 5 filtered out; finished in 0.00s\n");
        let e = ending(&v, true, 500, &Moment::default(), None);
        assert!(e[0].contains("no tests"), "{e:?}");
        assert!(!e[0].contains('🌸'));
    }

    #[test]
    fn it_talks_about_each_piece_once() {
        let mut v = View::new(Kind::Build, "sigil-top", Some(60_000));
        v.phase = Phase::Making; v.total = 340; v.done = 12; v.now = vec!["ring".into(), "weird-thing".into()];
        let a = progress(&mut v, 5_000).unwrap();
        assert!(a.contains("12 of 340") && a.contains("ring, which keeps connections private"), "{a}");
        let b = progress(&mut v, 20_000).unwrap();
        assert!(b.contains("weird-thing"), "{b}");
        let c = progress(&mut v, 30_000).unwrap();
        assert!(c.contains("Still on ring"), "{c}");
    }

    #[test]
    fn the_happy_moments_are_only_said_when_true() {
        let mut v = View::new(Kind::Build, "sigil-top", None);
        v.made = 3; v.total = 340; v.already = 337;
        let e = ending(&v, true, 38_000, &Moment { broken_for_ms: Some(240_000), streak: 5 }, None).join("\n");
        assert!(e.contains("sigil-top is ready. It took 38 seconds.") && e.contains("It was broken 4 minutes ago, and now it works.") && e.contains("337 of its 340"), "{e}");
        let e = ending(&v, true, 38_000, &Moment { broken_for_ms: None, streak: 4 }, None).join("\n");
        assert!(!e.contains("in a row") && !e.contains("broken"), "{e}");
        v.made = 0;
        assert!(ending(&v, true, 300, &Moment::default(), None)[0].contains("nothing to make"));
    }

    #[test]
    fn lengths_sound_like_a_person() {
        for (ms, want) in [(200, "a second"), (1_400, "a second"), (38_000, "38 seconds"), (95_000, "1 minute and 35 seconds"), (240_000, "4 minutes"), (3_600_000, "1 hour"), (3_900_000, "1 hour and 5 minutes")] { assert_eq!(length(ms), want); }
        assert_eq!(about(41_000), "about 40 seconds");
        assert_eq!(about(100_000), "about 2 minutes");
        assert_eq!(about(2_000), "a couple of seconds");
    }

    #[test]
    fn the_garden_is_always_the_same_width() {
        for (d, t) in [(0, 0), (0, 10), (3, 10), (10, 10), (99, 10)] { assert_eq!(garden(d, t, 24, false).chars().count(), 24); }
        assert_eq!(garden(10, 10, 4, false), "✿✿✿✿");
        assert_eq!(garden(1, 4, 4, false), "✿❀··");
    }

    #[test]
    fn the_dictionary_is_well_formed() {
        for w in ["ring", "tokio-util", "sigil-top", "sigil-top-base", "serde", "winterfell"] { assert!(words::piece(w).is_some(), "{w}"); }
        assert_eq!(words::piece("serde_json"), Some("reads and writes the notes programs send each other"));
        assert_eq!(words::piece("fluxc"), Some("is Flux itself"));
        assert_eq!((known_as("fluxc_core"), known_as("my_own_thing")), ("fluxc-core".into(), "my_own_thing".into()));
        assert_eq!(words::piece("ringbuf"), None, "a name that only starts the same must not match");
        assert!(words::trouble(Some("E0382"), "").unwrap().contains("handed over"));
        assert!(words::trouble(None, "this file contains an unclosed delimiter").unwrap().contains("bracket"));
        assert_eq!(words::trouble(Some("E9999"), "something new"), None, "never guess");
    }
}
