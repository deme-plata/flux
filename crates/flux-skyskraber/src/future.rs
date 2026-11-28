//! The tower's future, folded small enough for a browser — `skyskraber-future.json`.
//!
//! A chronos lifetime ([`crate::life`]) writes one JSON line per simulated day: 93,504 lines
//! and ~109 MB for 256 years. The 3D explorer on quillon.xyz cannot fetch that, and it must
//! not invent a smaller stand-in either. So this module reads a finished lifetime ONCE and
//! folds it into one row per year (plus one row per week for the first two years, where the
//! money ramp happens), with every number traceable to the days it came from.
//!
//! It refuses a dataset it cannot vouch for:
//! * the bytes of `days.jsonl` must hash (BLAKE3) to the value its `manifest.json` records;
//! * days must run 0, 1, 2, … with no gap, and the count must equal `manifest.days`;
//! * every record's `head` must equal `BLAKE3(previous head ‖ day_hash)` — the same fold
//!   [`crate::life::run_life`] performs — and the last one must equal `manifest.head`.
//!
//! The first check binds the numbers, the other two bind the order and the length. What it
//! cannot prove is that the manifest itself is the one published; the output carries the
//! head so anyone can compare it with the published reports.
//!
//! "Days of wages" is computed from the crate's own workforce
//! ([`crate::Building::quillon_default`]), never from a typed-in constant.

use crate::life::{DayRecord, Manifest};
use serde::{Deserialize, Serialize};
use std::fs::File;
use std::io::{BufRead, BufReader};
use std::path::Path;

/// Version tag of the JSON this module writes. Bump it when a field changes meaning.
pub const FUTURE_SCHEMA: &str = "skyskraber-future/1";
/// Micro-QUG per QUG.
pub const UQUG_PER_QUG: f64 = 1_000_000.0;
/// Days per row in the opening-ramp series.
pub const RAMP_WEEK_DAYS: u64 = 7;
/// How many days the ramp series covers (two Julian years, rounded up to whole weeks).
pub const RAMP_DAYS: u64 = 735;

#[derive(Debug, thiserror::Error)]
pub enum FutureError {
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
    #[error("json at day line {line}: {msg}")]
    Json { line: u64, msg: String },
    #[error("manifest: {0}")]
    Manifest(String),
    #[error("days.jsonl BLAKE3 {got} does not match the manifest's {want}")]
    FileHash { got: String, want: String },
    #[error("day {got} where day {want} was expected (gap or reorder)")]
    DayOrder { got: u64, want: u64 },
    #[error("head chain broken at day {day}: record says {got}, recomputed {want}")]
    HeadChain { day: u64, got: String, want: String },
    #[error("life ends at head {got}, manifest says {want}")]
    FinalHead { got: String, want: String },
    #[error("{got} days read, manifest says {want}")]
    DayCount { got: u64, want: u64 },
}

/// One column per measured quantity, one entry per year. Columns keep the JSON small and
/// let the page index everything by year with no lookups.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct YearSeries {
    pub year: Vec<u32>,
    pub days: Vec<u32>,
    pub vault_bars_end: Vec<u32>,
    pub vault_bars_max: Vec<u32>,
    pub bars_offloaded: Vec<u32>,
    pub relieve_actions: Vec<u32>,
    pub vault_refused: Vec<u32>,
    pub treasury_days_end: Vec<f64>,
    pub treasury_days_min: Vec<f64>,
    pub revenue_qug: Vec<f64>,
    pub wages_paid: Vec<u32>,
    pub payroll_failed: Vec<u32>,
    pub surplus_fund_qug_end: Vec<f64>,
    pub served: Vec<u64>,
    pub served_cum: Vec<u64>,
    pub avg_wait_mean_s: Vec<f64>,
    pub p95_wait_max_s: Vec<u64>,
    pub audit_entries_end: Vec<u64>,
    pub anchors_end: Vec<u64>,
    pub chain_ok_all: Vec<bool>,
    pub operating_mean: Vec<f64>,
    pub operating_min: Vec<f64>,
    pub health_mean: Vec<f64>,
    pub wisdom_mean: Vec<f64>,
    pub talks: Vec<u32>,
    /// The life's BLAKE3 head on the last day of the year.
    pub head_end: Vec<String>,
}

/// The opening ramp, one row per week: the stretch where fees still trail wages.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct RampSeries {
    pub day_start: Vec<u64>,
    pub treasury_days_min: Vec<f64>,
    pub treasury_days_end: Vec<f64>,
    /// That week's custody revenue divided by that week's wage bill.
    pub revenue_over_wages: Vec<f64>,
    pub vault_bars_end: Vec<u32>,
    pub payroll_failed: Vec<u32>,
}

/// The moments a reader should be able to jump to. Every field is a measured day number.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct LifeEvents {
    /// Lowest end-of-day treasury, in days of wages, and the day it happened.
    pub lowest_treasury_day: u64,
    pub lowest_treasury_days: f64,
    /// First day the day's custody revenue covered the day's wages.
    pub first_self_sustaining_day: Option<u64>,
    /// First day money moved into the surplus fund.
    pub first_surplus_sweep_day: Option<u64>,
    /// First day bars were shipped off-site because the vault was nearly full.
    pub first_relieve_action_day: Option<u64>,
    pub first_payroll_failure_day: Option<u64>,
    pub first_vault_refusal_day: Option<u64>,
    pub first_chain_break_day: Option<u64>,
    pub total_payroll_failures: u64,
    pub total_vault_refusals: u64,
    pub total_bars_offloaded: u64,
    pub total_served: u64,
    pub surplus_fund_qug_end: f64,
}

/// One lifetime, folded.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct FutureScenario {
    pub id: String,
    pub label: String,
    pub scenario: String,
    pub seed: u64,
    pub hardened: bool,
    pub endowment_qug: f64,
    pub daily_income_qug: f64,
    pub years: u32,
    pub days: u64,
    pub twin_version: String,
    /// `manifest.head`, verified against the recomputed chain.
    pub head: String,
    /// BLAKE3 of `days.jsonl`, verified against the manifest.
    pub days_blake3: String,
    pub vault_capacity: u32,
    pub wages_per_day_qug: f64,
    pub events: LifeEvents,
    pub per_year: YearSeries,
    pub ramp: RampSeries,
}

/// The whole file the page loads.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct FutureFile {
    pub schema: String,
    pub generated_by: String,
    pub provenance: String,
    pub scenarios: Vec<FutureScenario>,
}

fn qug(u: u128) -> f64 {
    u as f64 / UQUG_PER_QUG
}
fn round(x: f64, digits: i32) -> f64 {
    let p = 10f64.powi(digits);
    (x * p).round() / p
}

/// One day of wages for the canonical workforce, in uQUG — the same sum the day script uses
/// for its surplus cap and its reserve rule.
pub fn wages_per_day_uqug() -> u128 {
    let b = crate::Building::quillon_default().expect("canonical blueprint validates");
    b.workforce.workers.iter().map(|w| w.wage_uqug).sum()
}

/// Running totals for the year being folded.
#[derive(Default)]
struct YearAcc {
    year: u32,
    days: u32,
    vault_bars_end: u32,
    vault_bars_max: u32,
    bars_offloaded: u32,
    relieve_actions: u32,
    vault_refused: u32,
    treasury_end: u128,
    treasury_min: Option<u128>,
    revenue: u128,
    wages_paid: u32,
    payroll_failed: u32,
    surplus_end: u128,
    served: u64,
    avg_wait_sum: f64,
    p95_max: u64,
    audit_end: u64,
    anchors_end: u64,
    chain_ok_all: bool,
    op_sum: f64,
    op_min: f64,
    health_sum: f64,
    wisdom_sum: f64,
    talks: u32,
    head_end: String,
}

impl YearAcc {
    fn start(year: u32) -> Self {
        Self { year, chain_ok_all: true, op_min: f64::INFINITY, ..Default::default() }
    }
    fn add(&mut self, d: &DayRecord) {
        self.days += 1;
        self.vault_bars_end = d.vault_bars as u32;
        self.vault_bars_max = self.vault_bars_max.max(d.vault_bars as u32);
        self.bars_offloaded += d.bars_offloaded;
        self.relieve_actions += d.relieve_actions;
        self.vault_refused += d.vault_refused;
        self.treasury_end = d.treasury_uqug;
        self.treasury_min = Some(self.treasury_min.map_or(d.treasury_uqug, |m| m.min(d.treasury_uqug)));
        self.revenue += d.treasury_refilled_uqug;
        self.wages_paid += d.payroll_paid;
        self.payroll_failed += d.payroll_failed;
        self.surplus_end = d.surplus_fund_uqug;
        self.served += d.served_day;
        self.avg_wait_sum += d.transport.avg_wait_s;
        self.p95_max = self.p95_max.max(d.transport.p95_wait_s);
        self.audit_end = d.audit_entries as u64;
        self.anchors_end = d.anchors as u64;
        self.chain_ok_all &= d.chain_ok;
        self.op_sum += d.operating.total;
        self.op_min = self.op_min.min(d.operating.total);
        self.health_sum += d.building_health;
        self.wisdom_sum += d.wisdom_index;
        self.talks += d.talks_held as u32;
        self.head_end = d.head.clone();
    }
    fn push(self, s: &mut YearSeries, served_cum: &mut u64, wages: f64) {
        let n = self.days.max(1) as f64;
        *served_cum += self.served;
        s.year.push(self.year);
        s.days.push(self.days);
        s.vault_bars_end.push(self.vault_bars_end);
        s.vault_bars_max.push(self.vault_bars_max);
        s.bars_offloaded.push(self.bars_offloaded);
        s.relieve_actions.push(self.relieve_actions);
        s.vault_refused.push(self.vault_refused);
        s.treasury_days_end.push(round(self.treasury_end as f64 / wages, 2));
        s.treasury_days_min.push(round(self.treasury_min.unwrap_or(0) as f64 / wages, 2));
        s.revenue_qug.push(round(qug(self.revenue), 3));
        s.wages_paid.push(self.wages_paid);
        s.payroll_failed.push(self.payroll_failed);
        s.surplus_fund_qug_end.push(round(qug(self.surplus_end), 3));
        s.served.push(self.served);
        s.served_cum.push(*served_cum);
        s.avg_wait_mean_s.push(round(self.avg_wait_sum / n, 1));
        s.p95_wait_max_s.push(self.p95_max);
        s.audit_entries_end.push(self.audit_end);
        s.anchors_end.push(self.anchors_end);
        s.chain_ok_all.push(self.chain_ok_all);
        s.operating_mean.push(round(self.op_sum / n, 4));
        s.operating_min.push(round(if self.op_min.is_finite() { self.op_min } else { 0.0 }, 4));
        s.health_mean.push(round(self.health_sum / n, 4));
        s.wisdom_mean.push(round(self.wisdom_sum / n, 4));
        s.talks.push(self.talks);
        s.head_end.push(self.head_end);
    }
}

#[derive(Default)]
struct WeekAcc {
    day_start: u64,
    days: u64,
    treasury_min: Option<u128>,
    treasury_end: u128,
    revenue: u128,
    vault_bars_end: u32,
    payroll_failed: u32,
}

impl WeekAcc {
    fn push(self, r: &mut RampSeries, wages: f64) {
        r.day_start.push(self.day_start);
        r.treasury_days_min.push(round(self.treasury_min.unwrap_or(0) as f64 / wages, 2));
        r.treasury_days_end.push(round(self.treasury_end as f64 / wages, 2));
        r.revenue_over_wages.push(round(self.revenue as f64 / (wages * self.days.max(1) as f64), 3));
        r.vault_bars_end.push(self.vault_bars_end);
        r.payroll_failed.push(self.payroll_failed);
    }
}

fn read_manifest(dir: &Path) -> Result<Manifest, FutureError> {
    let text = std::fs::read_to_string(dir.join("manifest.json"))?;
    serde_json::from_str(&text).map_err(|e| FutureError::Manifest(e.to_string()))
}

/// Fold one finished lifetime directory into a [`FutureScenario`], verifying it on the way.
pub fn fold_life(dir: &Path, id: &str, label: &str) -> Result<FutureScenario, FutureError> {
    let manifest = read_manifest(dir)?;
    let want_file = manifest
        .files
        .iter()
        .find(|f| Path::new(&f.path).file_name().map_or(false, |n| n == "days.jsonl"))
        .ok_or_else(|| FutureError::Manifest("no days.jsonl entry in files".into()))?
        .blake3
        .clone();
    let wages_u = wages_per_day_uqug();
    let wages = wages_u as f64;

    let mut reader = BufReader::with_capacity(1 << 20, File::open(dir.join("days.jsonl"))?);
    let mut file_hash = blake3::Hasher::new();
    let mut head = [0u8; 32];
    let mut line = String::new();
    let mut next_day = 0u64;

    let mut per_year = YearSeries::default();
    let mut ramp = RampSeries::default();
    let mut ev = LifeEvents { lowest_treasury_days: f64::INFINITY, ..Default::default() };
    let mut lowest_u: Option<u128> = None;
    let mut year: Option<YearAcc> = None;
    let mut week: Option<WeekAcc> = None;
    let mut served_cum = 0u64;
    let mut vault_capacity = 0u32;

    loop {
        line.clear();
        if reader.read_line(&mut line)? == 0 {
            break;
        }
        file_hash.update(line.as_bytes());
        let body = line.trim_end();
        if body.is_empty() {
            continue;
        }
        let d: DayRecord =
            serde_json::from_str(body).map_err(|e| FutureError::Json { line: next_day, msg: e.to_string() })?;
        if d.day != next_day {
            return Err(FutureError::DayOrder { got: d.day, want: next_day });
        }
        let mut h = blake3::Hasher::new();
        h.update(&head);
        h.update(d.day_hash.as_bytes());
        head = *h.finalize().as_bytes();
        let recomputed = hex::encode(head);
        if recomputed != d.head {
            return Err(FutureError::HeadChain { day: d.day, got: d.head.clone(), want: recomputed });
        }
        vault_capacity = d.vault_capacity as u32;

        // Events — every one a measured day number.
        if lowest_u.map_or(true, |l| d.treasury_uqug < l) {
            lowest_u = Some(d.treasury_uqug);
            ev.lowest_treasury_day = d.day;
        }
        if ev.first_self_sustaining_day.is_none() && d.treasury_refilled_uqug >= wages_u {
            ev.first_self_sustaining_day = Some(d.day);
        }
        if ev.first_surplus_sweep_day.is_none() && d.surplus_swept_uqug > 0 {
            ev.first_surplus_sweep_day = Some(d.day);
        }
        if ev.first_relieve_action_day.is_none() && d.relieve_actions > 0 {
            ev.first_relieve_action_day = Some(d.day);
        }
        if ev.first_payroll_failure_day.is_none() && d.payroll_failed > 0 {
            ev.first_payroll_failure_day = Some(d.day);
        }
        if ev.first_vault_refusal_day.is_none() && d.vault_refused > 0 {
            ev.first_vault_refusal_day = Some(d.day);
        }
        if ev.first_chain_break_day.is_none() && !d.chain_ok {
            ev.first_chain_break_day = Some(d.day);
        }
        ev.total_payroll_failures += d.payroll_failed as u64;
        ev.total_vault_refusals += d.vault_refused as u64;
        ev.total_bars_offloaded += d.bars_offloaded as u64;
        ev.total_served += d.served_day;
        ev.surplus_fund_qug_end = round(qug(d.surplus_fund_uqug), 3);

        // Year fold.
        if year.as_ref().map_or(true, |y| y.year != d.year) {
            if let Some(done) = year.take() {
                done.push(&mut per_year, &mut served_cum, wages);
            }
            year = Some(YearAcc::start(d.year));
        }
        year.as_mut().expect("year started").add(&d);

        // Weekly ramp fold.
        if d.day < RAMP_DAYS {
            let ws = d.day - d.day % RAMP_WEEK_DAYS;
            if week.as_ref().map_or(true, |w| w.day_start != ws) {
                if let Some(done) = week.take() {
                    done.push(&mut ramp, wages);
                }
                week = Some(WeekAcc { day_start: ws, ..Default::default() });
            }
            let w = week.as_mut().expect("week started");
            w.days += 1;
            w.treasury_min = Some(w.treasury_min.map_or(d.treasury_uqug, |m| m.min(d.treasury_uqug)));
            w.treasury_end = d.treasury_uqug;
            w.revenue += d.treasury_refilled_uqug;
            w.vault_bars_end = d.vault_bars as u32;
            w.payroll_failed += d.payroll_failed;
        }
        next_day += 1;
    }
    if let Some(done) = year.take() {
        done.push(&mut per_year, &mut served_cum, wages);
    }
    if let Some(done) = week.take() {
        done.push(&mut ramp, wages);
    }

    let got_file = file_hash.finalize().to_hex().to_string();
    if got_file != want_file {
        return Err(FutureError::FileHash { got: got_file, want: want_file });
    }
    if next_day != manifest.days {
        return Err(FutureError::DayCount { got: next_day, want: manifest.days });
    }
    let final_head = hex::encode(head);
    if final_head != manifest.head {
        return Err(FutureError::FinalHead { got: final_head, want: manifest.head.clone() });
    }
    ev.lowest_treasury_days = round(lowest_u.unwrap_or(0) as f64 / wages, 2);

    let cfg = &manifest.config;
    Ok(FutureScenario {
        id: id.to_string(),
        label: label.to_string(),
        scenario: cfg.scenario.clone(),
        seed: cfg.seed,
        hardened: cfg.hardened,
        endowment_qug: qug(cfg.endowment_uqug),
        daily_income_qug: qug(cfg.daily_income_uqug),
        years: cfg.years,
        days: manifest.days,
        twin_version: manifest.twin_version.clone(),
        head: manifest.head.clone(),
        days_blake3: got_file,
        vault_capacity,
        wages_per_day_qug: qug(wages_u),
        events: ev,
        per_year,
        ramp,
    })
}

/// A default one-line label for a lifetime, read from its own config.
pub fn default_label(dir: &Path) -> Result<String, FutureError> {
    let m = read_manifest(dir)?;
    let c = &m.config;
    Ok(format!(
        "{} blueprint · endowment {} QUG · seed {} · {} years",
        if c.hardened { "hardened" } else { "standard" },
        qug(c.endowment_uqug),
        c.seed,
        c.years
    ))
}

/// Write `file` atomically: temp file beside it, then rename (an interrupted run never
/// leaves a half-written JSON where the page will look).
pub fn write_atomic(path: &Path, file: &FutureFile) -> Result<(), FutureError> {
    let text = serde_json::to_string(file).map_err(|e| FutureError::Manifest(e.to_string()))?;
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, text)?;
    std::fs::rename(&tmp, path)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    /// A day line in the exact shape `life.rs` writes (copied from a real day 0 record).
    fn day_line(day: u64, treasury: u128, bars: usize, refilled: u128, paid: u32, failed: u32, fund: u128, head: &str) -> String {
        let year = crate::life::year_of(day);
        serde_json::json!({
            "day": day, "year": year, "doy": 0, "seed": day * 7 + 1, "served_day": 81,
            "transport": {"served": 81 * (day + 1), "pending": 0, "avg_wait_s": 30.0, "p95_wait_s": 40 + (day % 9),
                          "robot_share": 0.92, "mean_batch": 1.0, "mean_route_s": 60.0},
            "vault_bars": bars, "vault_capacity": 8000, "vault_refused": 0, "withdraw_refused": 0,
            "anchors": day + 1, "audit_entries": 5 * (day + 1), "chain_ok": true,
            "treasury_uqug": treasury, "payroll_paid": paid, "payroll_failed": failed, "talks_held": 1,
            "wisdom_index": 0.6,
            "operating": {"total": 0.9, "components": {"flow": 1.0, "payroll_reliability": 1.0, "utilization": 0.6,
                          "autonomy_band": 1.0, "custody_integrity": 1.0}, "verdict": "ok"},
            "building_health": 0.75, "refill_decisions": 0, "add_car_decisions": 0,
            "treasury_refilled_uqug": refilled, "refill_actions": 0,
            "bars_offloaded": if day == 500 { 512 } else { 0 }, "relieve_actions": if day == 500 { 1 } else { 0 },
            "surplus_swept_uqug": if day == 600 { 7 } else { 0 }, "surplus_fund_uqug": fund,
            "state_commitment": "00", "day_hash": format!("{day:032x}"), "head": head
        })
        .to_string()
    }

    /// Writes an 800-day life (three calendar years) with a correct head chain and manifest.
    /// Returns the folder and the per-day treasury so tests can check the fold.
    fn synthetic_life(tag: &str) -> (std::path::PathBuf, Vec<u128>) {
        // Same scratch convention as the life test: the array when asked, else the temp dir
        // (these files are ~1 MB and removed at the end of each test).
        let base = std::env::var_os("SKYSKRABER_TEST_SCRATCH").map(std::path::PathBuf::from).unwrap_or_else(std::env::temp_dir);
        let dir = base.join(format!("skyskraber-future-test-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let wages = wages_per_day_uqug();
        let mut head = [0u8; 32];
        let mut text = String::new();
        let mut treasury = Vec::new();
        for day in 0..800u64 {
            // Dip to its lowest on day 207, then recover — the measured shape of the ramp.
            let t = if day == 207 { wages * 31 } else { wages * 40 + day as u128 };
            let refilled = if day >= 208 { wages + 1 } else { wages / 2 };
            let fund = if day >= 600 { 7 } else { 0 };
            let mut h = blake3::Hasher::new();
            h.update(&head);
            h.update(format!("{day:032x}").as_bytes());
            head = *h.finalize().as_bytes();
            text.push_str(&day_line(day, t, (2 * (day + 1)) as usize, refilled, 72, u32::from(day == 3), fund, &hex::encode(head)));
            text.push('\n');
            treasury.push(t);
        }
        std::fs::write(dir.join("days.jsonl"), &text).unwrap();
        let manifest = serde_json::json!({
            "twin_version": "test", "days": 800, "head": hex::encode(head),
            "config": {"scenario": "custom", "years": 3, "seed": 42, "hardened": false,
                       "endowment_uqug": 4_000_000u64, "daily_income_uqug": 0, "out": dir, "ticks": false},
            "first_insolvent_day": null, "first_vault_refusal_day": null, "first_refill_decision_day": null,
            "first_add_car_decision_day": null, "first_refill_action_day": null, "first_relieve_action_day": 500,
            "total_treasury_refilled_uqug": 0, "total_bars_offloaded": 512, "total_surplus_swept_uqug": 7,
            "total_payroll_failures": 1, "total_vault_refusals": 0, "chain_breaks": 0,
            "emsec_total": 0.5, "emsec_hardened_total": 0.9, "started_unix": 0, "finished_unix": 1,
            "files": [{"path": "days.jsonl", "bytes": text.len(), "blake3": blake3::hash(text.as_bytes()).to_hex().to_string()}]
        });
        std::fs::File::create(dir.join("manifest.json")).unwrap().write_all(manifest.to_string().as_bytes()).unwrap();
        (dir, treasury)
    }

    #[test]
    fn folds_a_verified_life_into_years_weeks_and_events() {
        let (dir, treasury) = synthetic_life("fold");
        let s = fold_life(&dir, "best", "test life").expect("a consistent life folds");
        let wages = wages_per_day_uqug() as f64;

        // 800 days span calendar years 0, 1 and 2 (year_of uses 365.25-day years).
        assert_eq!(s.per_year.year, vec![0, 1, 2]);
        assert_eq!(s.per_year.days.iter().map(|d| *d as u64).sum::<u64>(), 800);
        assert_eq!(s.per_year.days[0], 366); // days 0..=365 have floor(d/365.25) == 0
        // Year-end snapshot = the last day of that year.
        let last0 = s.per_year.days[0] as usize - 1;
        assert_eq!(s.per_year.vault_bars_end[0], (2 * (last0 + 1)) as u32);
        assert_eq!(s.per_year.treasury_days_end[0], round(treasury[last0] as f64 / wages, 2));
        // The dip on day 207 is year 0's minimum and the life's lowest point.
        assert_eq!(s.per_year.treasury_days_min[0], 31.0);
        assert_eq!(s.events.lowest_treasury_day, 207);
        assert_eq!(s.events.lowest_treasury_days, 31.0);
        // Fees cover wages from day 208; the sweep, the offload and the one failed wage are dated.
        assert_eq!(s.events.first_self_sustaining_day, Some(208));
        assert_eq!(s.events.first_relieve_action_day, Some(500));
        assert_eq!(s.events.first_surplus_sweep_day, Some(600));
        assert_eq!(s.events.first_payroll_failure_day, Some(3));
        assert_eq!(s.events.total_payroll_failures, 1);
        assert_eq!(s.events.total_bars_offloaded, 512);
        // Cumulative riders are the running sum of each year's riders.
        assert_eq!(*s.per_year.served_cum.last().unwrap(), 81 * 800);
        assert_eq!(s.events.total_served, 81 * 800);
        // Ramp: whole weeks over the first 735 days; the week holding day 207 shows the dip.
        assert_eq!(s.ramp.day_start.len(), 105);
        let wk = s.ramp.day_start.iter().position(|d| *d == 203).unwrap();
        assert_eq!(s.ramp.treasury_days_min[wk], 31.0);
        assert!(s.ramp.revenue_over_wages[0] < 1.0 && *s.ramp.revenue_over_wages.last().unwrap() >= 1.0);
        // The output names the very head and file hash it verified.
        assert_eq!(s.head.len(), 64);
        assert_eq!(s.days_blake3.len(), 64);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn refuses_an_edited_number() {
        let (dir, _) = synthetic_life("edit");
        let p = dir.join("days.jsonl");
        let text = std::fs::read_to_string(&p).unwrap();
        // Change one treasury figure, keep every hash field: only the file hash can notice.
        let line5 = text.lines().nth(5).unwrap().to_string();
        let edited = line5.replacen("\"treasury_uqug\":", "\"treasury_uqug\":9", 1);
        assert_ne!(line5, edited);
        std::fs::write(&p, text.replacen(&line5, &edited, 1)).unwrap();
        assert!(matches!(fold_life(&dir, "x", "x"), Err(FutureError::FileHash { .. })));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn refuses_a_truncated_or_reordered_life() {
        // Truncated, with the manifest's file hash "fixed up" to match: the day count and the
        // final head still disagree with the manifest.
        let (dir, _) = synthetic_life("trunc");
        let p = dir.join("days.jsonl");
        let text = std::fs::read_to_string(&p).unwrap();
        let cut: String = text.lines().take(700).map(|l| format!("{l}\n")).collect();
        std::fs::write(&p, &cut).unwrap();
        let mpath = dir.join("manifest.json");
        let mut m: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&mpath).unwrap()).unwrap();
        m["files"][0]["blake3"] = serde_json::Value::String(blake3::hash(cut.as_bytes()).to_hex().to_string());
        std::fs::write(&mpath, m.to_string()).unwrap();
        assert!(matches!(fold_life(&dir, "x", "x"), Err(FutureError::DayCount { got: 700, want: 800 })));
        let _ = std::fs::remove_dir_all(&dir);

        // Two days swapped: refused at the first out-of-order day.
        let (dir, _) = synthetic_life("swap");
        let p = dir.join("days.jsonl");
        let mut lines: Vec<String> = std::fs::read_to_string(&p).unwrap().lines().map(String::from).collect();
        lines.swap(10, 11);
        std::fs::write(&p, lines.join("\n") + "\n").unwrap();
        assert!(matches!(fold_life(&dir, "x", "x"), Err(FutureError::DayOrder { got: 11, want: 10 })));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn wages_come_from_the_crate_workforce() {
        // 64 robots + 8 humans; the reserve rule and the surplus cap use this same sum.
        let w = wages_per_day_uqug();
        let b = crate::Building::quillon_default().unwrap();
        assert_eq!(b.workforce.workers.len(), 72);
        assert_eq!(w, b.workforce.workers.iter().map(|x| x.wage_uqug).sum::<u128>());
        assert!(w > 0);
    }
}
