//! Pictures in plain text: columns, bars, a "who worked when" of a build, a calendar, blocks on a chain.
//! Pure functions from numbers to lines. Colour is only added when the caller says the screen can show it.

type Rgb = (u8, u8, u8);
const EIGHTHS_UP: [char; 9] = [' ', '▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];
const EIGHTHS_ACROSS: [char; 9] = [' ', '▏', '▎', '▍', '▌', '▋', '▊', '▉', '█'];
const PALETTE: [Rgb; 6] = [(244, 143, 177), (255, 183, 77), (129, 199, 132), (100, 181, 246), (149, 117, 205), (77, 208, 225)];
const DIM: Rgb = (120, 120, 130);

fn ink(s: &str, c: Rgb, on: bool) -> String { if on && !s.trim().is_empty() { format!("\x1b[38;2;{};{};{}m{s}\x1b[0m", c.0, c.1, c.2) } else { s.to_string() } }
fn blend(a: Rgb, b: Rgb, t: f64) -> Rgb { let m = |x: u8, y: u8| (x as f64 + (y as f64 - x as f64) * t.clamp(0.0, 1.0)) as u8; (m(a.0, b.0), m(a.1, b.1), m(a.2, b.2)) }
fn wide(s: &str) -> usize { s.chars().count() }
fn pad(s: &str, n: usize) -> String { let w = wide(s); if w >= n { s.chars().take(n).collect() } else { format!("{s}{}", " ".repeat(n - w)) } }
fn rpad(s: &str, n: usize) -> String { let w = wide(s); if w >= n { s.to_string() } else { format!("{}{s}", " ".repeat(n - w)) } }

pub fn number(v: f64) -> String {
    if v.abs() >= 1000.0 {
        let n = v.round() as i64; let s = n.abs().to_string();
        let mut out = String::new();
        for (i, c) in s.chars().enumerate() { if i > 0 && (s.len() - i) % 3 == 0 { out.push(','); } out.push(c); }
        return if n < 0 { format!("-{out}") } else { out };
    }
    if v == v.round() || v.abs() >= 100.0 { format!("{}", v.round()) } else if v.abs() >= 10.0 { format!("{v:.1}").trim_end_matches(".0").into() } else { let s = format!("{v:.2}"); s.trim_end_matches('0').trim_end_matches('.').to_string() }
}

/// A round number at or a little above the largest value, so the scale reads well.
pub fn nice_top(m: f64) -> f64 {
    if !(m > 0.0) { return 1.0; }
    let p = 10f64.powf(m.log10().floor());
    for k in [1.0, 1.2, 1.5, 2.0, 2.5, 3.0, 4.0, 5.0, 6.0, 8.0, 10.0] { if k * p >= m * 0.999 { return k * p; } }
    10.0 * p
}

/// One small line: ▂▂▇▂▁▃
pub fn spark(values: &[f64]) -> String {
    let top = values.iter().cloned().fold(0.0, f64::max);
    values.iter().map(|v| if top <= 0.0 { '▁' } else { EIGHTHS_UP[((v / top * 8.0).round() as usize).clamp(1, 8)] }).collect()
}

pub struct Mark<'a> { pub at: usize, pub label: &'a str }

/// Standing columns, one per value, with a scale on the left and names underneath.
pub fn columns(data: &[(String, f64)], height: usize, width: usize, mark: Option<Mark>, colour: bool) -> Vec<String> {
    if data.is_empty() { return vec!["  (nothing to draw yet)".into()]; }
    let room = width.saturating_sub(10).max(10);
    let fits = (room / 2).max(1);
    let skip = data.len().saturating_sub(fits);
    let data = &data[skip..];
    let slot = (room / data.len()).clamp(2, 6);
    let bar = (slot - 1).max(1);
    let top = nice_top(data.iter().map(|d| d.1).fold(0.0, f64::max));
    let scale = [number(top), number(top / 2.0), "0".to_string()];
    let lw = scale.iter().map(|s| wide(s)).max().unwrap_or(1).max(3);
    let mut out = Vec::new();
    for row in (0..height).rev() {
        let tick = if row + 1 == height { Some(&scale[0]) } else if height >= 4 && row == height / 2 - 1 { Some(&scale[1]) } else { None };
        let mut line = format!("  {} {} ", rpad(tick.map(String::as_str).unwrap_or(""), lw), ink(if tick.is_some() { "┤" } else { "│" }, DIM, colour));
        for (i, (_, v)) in data.iter().enumerate() {
            let eighths = (v / top * (height * 8) as f64).round() as i64 - (row * 8) as i64;
            let mut c = EIGHTHS_UP[eighths.clamp(0, 8) as usize];
            if row == 0 && *v > 0.0 && c == ' ' { c = '▁'; }
            let base = PALETTE[if mark.as_ref().map(|m| i + skip >= m.at).unwrap_or(false) { 0 } else { 3 }];
            line.push_str(&ink(&c.to_string().repeat(bar), blend(blend(base, (40, 40, 70), 0.45), blend(base, (255, 255, 255), 0.25), row as f64 / height.max(2) as f64), colour));
            line.push_str(&" ".repeat(slot - bar));
        }
        out.push(line.trim_end().to_string());
    }
    let line_w = data.len() * slot;
    out.push(format!("  {} {}", rpad(&scale[2], lw), ink(&format!("┼{}", "─".repeat(line_w)), DIM, colour)));
    // names: as many as fit without touching, and always the last one
    let mut names = vec![' '; line_w + 12];
    let mut free_from = 0usize;
    let last = data.len() - 1;
    let last_at = last * slot;
    let last_len = wide(&data[last].0);
    let last_start = (last_at + bar).saturating_sub(last_len.max(bar));
    for (i, (n, _)) in data.iter().enumerate() {
        let at = if i == last { last_start } else { i * slot };
        let len = wide(n);
        if i != last && (at < free_from || at + len + 1 > last_start) { continue; }
        if i == last && at < free_from { continue; }
        for (k, c) in n.chars().enumerate() { if at + k < names.len() { names[at + k] = c; } }
        free_from = at + len + 1;
    }
    out.push(format!("  {}   {}", " ".repeat(lw), ink(names.iter().collect::<String>().trim_end(), DIM, colour)));
    if let Some(m) = mark {
        if m.at >= skip && m.at < skip + data.len() {
            out.push(format!("  {}   {}{}", " ".repeat(lw), " ".repeat((m.at - skip) * slot), ink(&format!("▲ {}", m.label), PALETTE[0], colour)));
        }
    }
    out
}

/// Lying bars, the biggest first as given: name, bar, what it says at the end.
pub fn bars(items: &[(String, f64, String)], width: usize, colour: bool) -> Vec<String> {
    let lw = items.iter().map(|i| wide(&i.0)).max().unwrap_or(0).min(26);
    let vw = items.iter().map(|i| wide(&i.2)).max().unwrap_or(0);
    let room = width.saturating_sub(lw + vw + 6).clamp(8, 48);
    let top = items.iter().map(|i| i.1).fold(0.0, f64::max).max(1e-9);
    items.iter().enumerate().map(|(i, (n, v, say))| {
        let eighths = ((v / top) * (room * 8) as f64).round().max(1.0) as usize;
        let mut b = "█".repeat(eighths / 8);
        if eighths % 8 > 0 { b.push(EIGHTHS_ACROSS[eighths % 8]); }
        let n = if wide(n) > lw { format!("{}…", n.chars().take(lw - 1).collect::<String>()) } else { n.clone() };
        format!("  {} {} {say}", pad(&n, lw), ink(&b, PALETTE[i % PALETTE.len()], colour))
    }).collect()
}

/// Who worked when: one row per piece, from the moment the build began.
pub fn waterfall(items: &[(String, u64, u64)], total_ms: u64, width: usize, say: &dyn Fn(u64) -> String, colour: bool) -> Vec<String> {
    if items.is_empty() || total_ms == 0 { return vec![]; }
    let lw = items.iter().map(|i| wide(&i.0)).max().unwrap_or(0).min(26);
    let room = width.saturating_sub(lw + 16).clamp(16, 60);
    let mut out = Vec::new();
    for (i, (n, a, b)) in items.iter().enumerate() {
        let x = |ms: u64| (ms.min(total_ms) as f64 / total_ms as f64 * (room * 8) as f64).round() as usize;
        let (s, e) = (x(*a) / 8 * 8, x(*b).max(x(*a) / 8 * 8 + 1));
        let mut bar = "█".repeat((e - s) / 8);
        if (e - s) % 8 > 0 { bar.push(EIGHTHS_ACROSS[(e - s) % 8]); }
        let n = if wide(n) > lw { format!("{}…", n.chars().take(lw - 1).collect::<String>()) } else { n.clone() };
        let used = s / 8 + wide(&bar);
        out.push(format!("  {} {}{}{}{} {}", pad(&n, lw), ink("│", DIM, colour), " ".repeat(s / 8), ink(&bar, PALETTE[i % PALETTE.len()], colour), " ".repeat(room.saturating_sub(used)), say(b.saturating_sub(*a))).trim_end().to_string());
    }
    let end = say(total_ms);
    out.push(format!("  {} {}{}{}", " ".repeat(lw), ink("└", DIM, colour), ink(&"─".repeat(room.saturating_sub(wide(&end) + 1)), DIM, colour), ink(&format!(" {end}"), DIM, colour)));
    out
}

/// A calendar: one column a week, one row a weekday, darker = more. `days` run in order, one per day; `first_weekday` 0 = Monday.
pub fn calendar(days: &[f64], first_weekday: usize, colour: bool) -> Vec<String> {
    let top = days.iter().cloned().fold(0.0, f64::max);
    let names = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];
    let weeks = (first_weekday + days.len() + 6) / 7;
    (0..7).map(|wd| {
        let mut l = format!("  {} ", ink(names[wd], DIM, colour));
        for w in 0..weeks {
            let i = (w * 7 + wd) as i64 - first_weekday as i64;
            if i < 0 || i as usize >= days.len() { l.push_str("   "); continue; }
            let v = days[i as usize];
            let k = if v <= 0.0 || top <= 0.0 { 0 } else { ((v / top).sqrt() * 4.0).ceil().clamp(1.0, 4.0) as usize };
            let g = [" ·", "░░", "▒▒", "▓▓", "██"][k];
            l.push_str(&format!("{} ", if k == 0 { ink(g, DIM, colour) } else { ink(if colour { "██" } else { g }, blend((30, 60, 40), (129, 230, 132), k as f64 / 4.0), colour) }));
        }
        l.trim_end().to_string()
    }).collect()
}

/// The chain itself: real blocks, each holding what it carries. (name under the block, inside it, gap to the one before)
pub fn chain(blocks: &[(String, String, String)], colour: bool) -> Vec<String> {
    let w = blocks.iter().map(|b| wide(&b.0).max(wide(&b.1) + 2)).max().unwrap_or(3).max(5);
    let mid = |s: &str, n: usize| { let l = n.saturating_sub(wide(s)); format!("{}{s}{}", " ".repeat(l / 2), " ".repeat(l - l / 2)) };
    let mut rows = vec![String::from("     "), "     ".into(), "  ╌╌╌".into(), "     ".into(), "     ".into()];
    for (i, (name, inside, gap)) in blocks.iter().enumerate() {
        let c = PALETTE[i % PALETTE.len()];
        if i > 0 {
            let g = wide(gap).max(2) + 2;
            rows[0].push_str(&" ".repeat(g)); rows[1].push_str(&ink(&mid(gap, g), DIM, colour)); rows[2].push_str(&ink(&"─".repeat(g), DIM, colour)); rows[3].push_str(&" ".repeat(g)); rows[4].push_str(&" ".repeat(g));
        }
        rows[0].push_str(&ink(&format!("┏{}┓", "━".repeat(w)), c, colour));
        rows[1].push_str(&ink(&format!("┃{}┃", mid("", w)), c, colour));
        rows[2].push_str(&format!("{}{}{}", ink("┫", c, colour), mid(inside, w), ink(if i + 1 == blocks.len() { "┃" } else { "┣" }, c, colour)));
        rows[3].push_str(&ink(&format!("┗{}┛", "━".repeat(w)), c, colour));
        rows[4].push_str(&ink(&format!(" {} ", mid(name, w)), DIM, colour));
    }
    rows.iter().map(|r| r.trim_end().to_string()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    fn d(v: &[f64]) -> Vec<(String, f64)> { v.iter().enumerate().map(|(i, x)| (format!("{}", i + 1), *x)).collect() }

    #[test]
    fn a_taller_number_is_a_taller_column() {
        let out = columns(&d(&[1.0, 2.0, 4.0]), 8, 60, None, false);
        let cells = |col: usize| out[..8].iter().filter(|l| { let at = 8 + col * 6; l.chars().nth(at).map(|c| c != ' ').unwrap_or(false) }).count();
        assert_eq!((cells(0), cells(1), cells(2)), (2, 4, 8), "{}", out.join("\n"));
    }
    #[test]
    fn nothing_and_zero_do_not_crash() {
        assert_eq!(columns(&[], 8, 60, None, false).len(), 1);
        let z = columns(&d(&[0.0, 0.0]), 6, 60, None, false);
        assert!(z.iter().all(|l| !l.contains('█')));
        assert_eq!(spark(&[]), "");
        assert_eq!(spark(&[0.0, 0.0]), "▁▁");
        assert!(waterfall(&[], 10, 80, &|_| String::new(), false).is_empty());
        assert!(chain(&[], false).len() == 5);
    }
    #[test]
    fn too_many_values_keep_the_newest_and_stay_inside_the_width() {
        let many: Vec<f64> = (0..500).map(|x| x as f64).collect();
        for w in [40, 80, 120] { for l in columns(&d(&many), 6, w, None, false) { assert!(wide(&l) <= w + 12, "{w}: {}", wide(&l)); } }
        let l = columns(&d(&many), 6, 80, None, false).join("\n");
        assert!(l.contains("500"), "the last name is always there");
    }
    #[test]
    fn scales_are_round() {
        for (m, t) in [(3.91, 4.0), (0.0, 1.0), (97.0, 100.0), (101.0, 120.0), (26_500.0, 30_000.0)] { assert!((nice_top(m) - t).abs() < t * 1e-9, "{m} -> {}", nice_top(m)); }
        assert_eq!(number(32169920.0), "32,169,920");
        assert_eq!(number(3.9), "3.9");
        assert_eq!(number(2.354), "2.35");
    }
    #[test]
    fn colour_never_changes_what_is_drawn() {
        let strip = |v: Vec<String>| v.iter().map(|l| super::super::watch::strip_ansi(l).trim_end().to_string()).collect::<Vec<_>>().join("\n");
        let a = [("serde".to_string(), 0u64, 400u64), ("tokio".to_string(), 300, 1000)];
        assert_eq!(strip(waterfall(&a, 1000, 80, &|m| format!("{m}"), true)), waterfall(&a, 1000, 80, &|m| format!("{m}"), false).join("\n"));
        assert_eq!(strip(columns(&d(&[1.0, 3.0]), 5, 50, None, true)), columns(&d(&[1.0, 3.0]), 5, 50, None, false).join("\n"));
        let b = [("a".to_string(), "214".to_string(), "".to_string()), ("b".to_string(), "198".to_string(), "1s".to_string())];
        assert_eq!(strip(chain(&b, true)), chain(&b, false).join("\n"));
    }
    #[test]
    fn a_piece_that_started_later_is_drawn_further_right() {
        let a = [("one".to_string(), 0u64, 500u64), ("two".to_string(), 500, 1000)];
        let o = waterfall(&a, 1000, 80, &|m| format!("{m}ms"), false);
        let first = |l: &str| l.chars().position(|c| c == '█').unwrap();
        assert!(first(&o[1]) > first(&o[0]) + 10, "{}", o.join("\n"));
    }
}
