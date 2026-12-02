//! quillon_balance_never_fell — Quillon Graph soundtrack, song 261, "The Balance That Never Fell (Én saldo faldt)".
//!
//! The day the 4.2 million QUG were dated (2 December 2026): three photographs of the vault (database copies of 2 June,
//! 11 July and 26 September), two of them matching the chain's own signed headers byte for byte; 6,451 wallets of which
//! ONE balance fell in 77 days, by one QUG; an old founder wallet that "sent" 1,450,331 QUG while holding 6,346. The
//! song is a detective story about books that wrote down who got paid but never who paid — and ends the day every coin
//! that leaves can fall again (node 114w: twenty doors shut, eight wallets on hold, "a hold is not a verdict").
//!
//! House rules as in quillon_twenty_three_minutes.rs: every number is read from the data file (BLAKE3 in the sheet) or
//! derived here; the program REFUSES to write anything if a check fails — a number the data no longer supports, a lyric
//! too long for Suno, or a forbidden word (function or route names, a full wallet address, a word that convicts the
//! pseudonymous owners). Nothing is written until every check has passed.
//!
//! Usage: quillon_balance_never_fell [DATA_JSON] [OUT_DIR]   (default /home/storage/qnk-song261-1202/{data/song261.json,out})
use flux_arxiv_latex::doc::{Block, Document};
use serde_json::Value;

const NO: u32 = 261;
const TITLE: &str = "The Balance That Never Fell (Én saldo faldt)";
const SLUG: &str = "quillon-261-the-balance-that-never-fell";
const STYLE_MAX: usize = 1000;
const LYRICS_MAX: usize = 3000;
const U: f64 = 1e24;

const STYLE: &str = "Nordic noir synthwave detective ballad, 92 BPM, D minor, deep analog bass pulse, ticking clock hi-hats, \
cold reverb piano motif, male baritone narrator half-spoken in the verses, wide soaring melodic chorus, tape-saturated \
drums, a counting-machine click under the bridge, one bar of silence before the last chorus, Danish hook line sung \
softly by a second voice, ends on a single held synth note that slowly falls a semitone";

/// Words the public song must not contain: code names that would point at the mechanism, and words that convict owners
/// whose identity is unknown.
const FORBIDDEN: &[&str] = &[
    "save_wallet", "max-wins", "max wins", "authoritative", "qcredit", "api", "route", "endpoint", "rocksdb",
    "thief", "thieves", "criminal", "scam", "scammer", "fraud", "stole",
];

fn get<'a>(v: &'a Value, p: &str) -> &'a Value {
    p.split('.').fold(v, |c, k| &c[k])
}
fn units(v: &Value, p: &str) -> f64 {
    let x = get(v, p);
    x.as_str().and_then(|s| s.parse::<f64>().ok()).or_else(|| x.as_f64()).unwrap_or_else(|| panic!("data: {p}"))
}
fn num(v: &Value, p: &str) -> f64 {
    get(v, p).as_f64().unwrap_or_else(|| panic!("data: {p}"))
}
fn commas(x: f64) -> String {
    let s = format!("{:.0}", x.abs());
    let mut o = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            o.push(',');
        }
        o.push(c);
    }
    o
}
/// 3,951,949 -> "three point nine five million"; 765,489 -> "seven hundred sixty-five thousand" (singable).
fn spoken(x: f64) -> String {
    const ONES: [&str; 20] = ["zero", "one", "two", "three", "four", "five", "six", "seven", "eight", "nine", "ten",
        "eleven", "twelve", "thirteen", "fourteen", "fifteen", "sixteen", "seventeen", "eighteen", "nineteen"];
    const TENS: [&str; 10] = ["", "", "twenty", "thirty", "forty", "fifty", "sixty", "seventy", "eighty", "ninety"];
    fn under1000(n: u64) -> String {
        let (h, r) = (n / 100, n % 100);
        let mut parts = Vec::new();
        if h > 0 {
            parts.push(format!("{} hundred", ONES[h as usize]));
        }
        if r > 0 {
            parts.push(if r < 20 { ONES[r as usize].to_string() } else if r % 10 == 0 { TENS[(r / 10) as usize].to_string() }
                       else { format!("{}-{}", TENS[(r / 10) as usize], ONES[(r % 10) as usize]) });
        }
        if parts.is_empty() { "zero".into() } else { parts.join(" ") }
    }
    if x >= 1e6 {
        let m = format!("{:.2}", x / 1e6);
        let (a, b) = m.split_once('.').unwrap();
        let b = b.trim_end_matches('0');
        if b.is_empty() { return format!("{} million", under1000(a.parse().unwrap())); }
        let digits: Vec<String> = b.chars().map(|c| ONES[c.to_digit(10).unwrap() as usize].to_string()).collect();
        format!("{} point {} million", under1000(a.parse().unwrap()), digits.join(" "))
    } else {
        format!("{} thousand", under1000((x / 1e3).round() as u64))
    }
}
fn fill(t: &str, pairs: &[(&str, String)]) -> String {
    let mut s = t.to_string();
    for (k, v) in pairs {
        s = s.replace(&format!("@@{k}@@"), v);
    }
    assert!(!s.contains("@@"), "unfilled token");
    s
}
fn esc(s: &str) -> String {
    s.replace('\\', "\\textbackslash{}").replace('&', "\\&").replace('%', "\\%").replace('$', "\\$").replace('#', "\\#")
        .replace('_', "\\_").replace('{', "\\{").replace('}', "\\}").replace('~', "\\textasciitilde{}")
}

const LYRICS: &str = "[Intro – spoken, low]
@@WALLETS@@ wallets. @@DAYS@@ days.
I counted every balance that went down.

[Verse 1]
Three photographs of the vault, laid out on the table:
June the second, July eleventh, September twenty-sixth.
First @@T1@@ — then @@T2@@ — then @@T3@@,
and the schedule only ever printed @@SCHED@@.

[Pre-Chorus]
Every payment has two hands,
one that gives, and one that takes away.

[Chorus]
One balance fell — only one —
in @@DAYS@@ days, by a single coin.
The books wrote down who got paid,
but never wrote down who paid.
(Én saldo faldt — kun én.)

[Verse 2]
An old key sent @@SENT@@ from a wallet holding @@FOUNDER@@;
it never had them, and it never lost them —
its balance even rose while the money left the door.
The guard we built to keep the old from overwriting the true
would never write a smaller number down — so every payment stayed.

[Bridge – spoken over the counting clicks]
Two of the photographs match the chain's own signatures,
byte for byte, at heights @@H2@@ and @@H3@@.
So we know when. We know how. We don't yet know who.
A hold is not a verdict.

[Verse 3]
Today the referee weighs the blocks against the vault:
@@RATIO@@ — nothing new since fall.
@@DOORS@@ doors were open; @@doors@@ doors are shut.
@@HOLD@@ wallets wait in the cold until the ledger's read aloud.

[Break – one bar of silence]

[Final Chorus]
One balance fell — only one —
in @@DAYS@@ days, by a single coin.
Now every coin that leaves will leave a mark,
and every hand that pays can fall.
(Én saldo faldt — nu falder de alle.)

[Outro – spoken]
@@WALLETS@@ wallets. Every one of them can fall now.";

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let data_path = a.get(1).cloned().unwrap_or("/home/storage/qnk-song261-1202/data/song261.json".into());
    let out_dir = a.get(2).cloned().unwrap_or("/home/storage/qnk-song261-1202/out".into());
    let bytes = std::fs::read(&data_path).expect("data");
    let v: Value = serde_json::from_slice(&bytes).expect("json");
    let dh = hex::encode(blake3::hash(&bytes).as_bytes());

    let (t1, t2, t3) = (units(&v, "copies.E1.total_units") / U, units(&v, "copies.E2.total_units") / U, units(&v, "copies.E3.total_units") / U);
    let days = ((num(&v, "copies.E3.ts") - num(&v, "copies.E2.ts")) / 86_400.0).round();
    let wallets = num(&v, "e3_wallets");
    let down = num(&v, "e2_to_e3_wallets_down");
    let lost = units(&v, "e2_to_e3_lost_units") / U;
    let sent = units(&v, "founder_sent_to_1ca3a232_units") / U;
    let founder = units(&v, "founder_e1_units") / U;
    let founder2 = units(&v, "founder_e2_units") / U;
    let sched = num(&v, "schedule_now_qug");
    let live = units(&v, "live_journal_total_units") / U;
    let excess = live - sched;
    let ratio = get(&v, "referee_ratio").as_str().expect("ratio").to_string();
    let doors = num(&v, "doors_closed");
    let hold = num(&v, "wallets_on_hold");
    let (h2, h3) = (num(&v, "copies.E2.root_matches_header"), num(&v, "copies.E3.root_matches_header"));

    let lyrics = fill(LYRICS, &[
        ("WALLETS", commas(wallets)), ("DAYS", format!("{days:.0}")), ("T1", spoken(t1)), ("T2", spoken(t2)), ("T3", spoken(t3)),
        ("SCHED", spoken(sched)), ("SENT", commas(sent)), ("FOUNDER", commas(founder)), ("H2", commas(h2)), ("H3", commas(h3)),
        ("RATIO", format!("one point {}", ratio.split('.').nth(1).unwrap_or("").chars().map(|c| if c == '0' { "zero" } else { "?" }).collect::<Vec<_>>().join(" "))),
        ("DOORS", ["", "", "", "", "", "", "", "", "", "", "", "", "", "", "", "", "", "", "", "", "Twenty"].get(doors as usize).unwrap_or(&"?").to_string()),
        ("HOLD", ["", "", "", "", "", "", "", "", "Eight"].get(hold as usize).unwrap_or(&"?").to_string()),
        ("doors", ["", "", "", "", "", "", "", "", "", "", "", "", "", "", "", "", "", "", "", "", "twenty"].get(doors as usize).unwrap_or(&"?").to_string()),
    ]);
    let (sc, lc) = (STYLE.chars().count(), lyrics.chars().count());
    let low = lyrics.to_lowercase();
    let hexrun = lyrics.split(|c: char| !c.is_ascii_hexdigit()).any(|w| w.len() >= 16);
    let checks: Vec<(&str, bool, String)> = vec![
        ("one balance fell in the interval", down == 1.0, format!("{down:.0}")),
        ("it fell by exactly one QUG", (lost - 1.0).abs() < 1e-9, format!("{lost}")),
        ("the interval is 77 days", days == 77.0, format!("{days}")),
        ("the vault grew at every photograph", t1 < t2 && t2 < t3 && t3 < live, format!("{t1:.0} < {t2:.0} < {t3:.0} < {live:.0}")),
        ("excess over the schedule is over 4 million", excess > 4.0e6, format!("{excess:.0}")),
        ("the old key sent > 200x what it held", sent > 200.0 * founder, format!("{sent:.0} vs {founder:.0}")),
        ("and its balance rose meanwhile", founder2 > founder, format!("{founder:.0} -> {founder2:.0}")),
        ("the referee agrees", ratio == "1.0000", ratio.clone()),
        ("both matching heights are tip + 1", h2 == 20_465_977.0 && h3 == 23_037_859.0, format!("{h2} {h3}")),
        ("twenty doors, eight holds", doors == 20.0 && hold == 8.0, format!("{doors} {hold}")),
        ("style fits Suno", sc <= STYLE_MAX, format!("{sc}")),
        ("lyrics fit Suno", lc <= LYRICS_MAX, format!("{lc}")),
        ("no forbidden word", FORBIDDEN.iter().all(|w| !low.contains(w) && !STYLE.to_lowercase().contains(w)),
         FORBIDDEN.iter().filter(|w| low.contains(*w)).cloned().collect::<Vec<_>>().join(",")),
        ("no wallet address in the lyrics", !hexrun, format!("{hexrun}")),
        ("the hold is called what it is", low.contains("a hold is not a verdict"), "present".into()),
    ];
    let bad: Vec<_> = checks.iter().filter(|c| !c.1).collect();
    for (w, ok, g) in &checks {
        eprintln!("  {} {w}: {g}", if *ok { "✓" } else { "✗" });
    }
    if !bad.is_empty() {
        eprintln!("{} check(s) failed: nothing written", bad.len());
        std::process::exit(1);
    }

    std::fs::create_dir_all(&out_dir).expect("out");
    std::fs::write(format!("{out_dir}/{SLUG}_STYLE.txt"), format!("{STYLE}\n")).expect("style");
    std::fs::write(format!("{out_dir}/{SLUG}_LYRICS.txt"), format!("{TITLE}\n\n{lyrics}\n")).expect("lyrics");
    let rows: String = checks.iter().map(|(w, _, g)| format!("{} & {} \\\\\n", esc(w), esc(g))).collect();
    let body = format!(
        "\\begin{{center}}{{\\Large\\bfseries Quillon Graph · song {NO}}}\\\\[2pt]{{\\large {}}}\\end{{center}}\n\
\\begin{{multicols}}{{2}}\\small\n{}\n\\columnbreak\n\\textbf{{Suno style}} ({sc} chars)\\par {}\\par\\medskip\n\
\\textbf{{Every number, checked}}\\par\\footnotesize\\begin{{tabular}}{{@{{}}p{{3.6cm}}p{{3.6cm}}@{{}}}}\n{rows}\\end{{tabular}}\\par\\medskip\n\
\\scriptsize Data BLAKE3 \\texttt{{{}}}. Measured 2 Dec 2026 from three Epsilon database copies (two match signed headers \
byte for byte), the public wallet history and the live node. Generated by \\texttt{{quillon\\_balance\\_never\\_fell.rs}}; \
it refuses to write if a check fails.\n\\end{{multicols}}\n",
        esc(TITLE), esc(&lyrics).replace('\n', "\\\\\n").replace("[", "\\textbf{[").replace("]", "]}"), esc(STYLE),
        dh.chars().collect::<Vec<_>>().chunks(16).map(|c| c.iter().collect::<String>()).collect::<Vec<_>>().join("\\allowbreak ")
    );
    let doc = Document::new("article").option("10pt").option("a4paper")
        .package_opt("geometry", &["a4paper", "margin=1.5cm"]).package("multicol").package_opt("inputenc", &["utf8"])
        .package_opt("fontenc", &["T1"]).package("lmodern").add(Block::Raw(body));
    let res = doc.compile_pdf(&out_dir, &format!("{SLUG}-sheet"));
    if !res.success {
        eprintln!("PDF failed:\n{}", res.log.lines().rev().take(25).collect::<Vec<_>>().into_iter().rev().collect::<Vec<_>>().join("\n"));
        std::process::exit(2);
    }
    println!("OK song {NO} \"{TITLE}\": style {sc} chars, lyrics {lc} chars, {} checks passed; data {}", checks.len(), &dh[..16]);
}
