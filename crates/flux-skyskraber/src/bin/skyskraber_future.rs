//! `skyskraber_future` — fold finished chronos lifetimes into the small JSON the 3D explorer's
//! time machine reads (`skyskraber-future.json`).
//!
//!   skyskraber_future --dataset best=/home/storage/skyskraber-chronos/best-1101/daily/A-std-s42 \
//!                     --dataset hardened=…/B-hard-s42 --dataset control=…/C-no-endow-s42 \
//!                     --label best="The tower that pays its way" \
//!                     --out /home/storage/skyskraber-chronos/future-1128/skyskraber-future.json
//!
//! Each dataset is verified (file BLAKE3, day order, head chain, final head) before a single
//! number is written; one refusal stops the whole run and nothing is written. The output is
//! replaced atomically.

use flux_skyskraber::future::{self, FutureFile, FUTURE_SCHEMA};
use std::path::PathBuf;
use std::time::Instant;

fn pairs(args: &[String], flag: &str) -> Vec<(String, String)> {
    args.windows(2)
        .filter(|w| w[0] == flag)
        .filter_map(|w| w[1].split_once('=').map(|(k, v)| (k.to_string(), v.to_string())))
        .collect()
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let datasets = pairs(&args, "--dataset");
    let labels = pairs(&args, "--label");
    let out = args.windows(2).find(|w| w[0] == "--out").map(|w| PathBuf::from(&w[1]));
    let (Some(out), false) = (out, datasets.is_empty()) else {
        eprintln!("usage: skyskraber_future --dataset <id>=<lifetime dir> [--dataset …] [--label <id>=<text>] --out <file.json>");
        std::process::exit(2);
    };

    let mut scenarios = Vec::new();
    for (id, dir) in &datasets {
        let dir = PathBuf::from(dir);
        let label = match labels.iter().find(|(k, _)| k == id) {
            Some((_, l)) => l.clone(),
            None => future::default_label(&dir).unwrap_or_else(|e| {
                eprintln!("✗ {id}: {e}");
                std::process::exit(1)
            }),
        };
        let t = Instant::now();
        match future::fold_life(&dir, id, &label) {
            Ok(s) => {
                eprintln!(
                    "✓ {id}: {} days, {} years verified in {:.1}s — head {}…, days.jsonl {}…, lowest treasury {} days of wages (day {}), wage failures {}",
                    s.days,
                    s.per_year.year.len(),
                    t.elapsed().as_secs_f64(),
                    &s.head[..16],
                    &s.days_blake3[..16],
                    s.events.lowest_treasury_days,
                    s.events.lowest_treasury_day,
                    s.events.total_payroll_failures
                );
                scenarios.push(s);
            }
            Err(e) => {
                eprintln!("✗ {id} REFUSED ({}): {e}", dir.display());
                std::process::exit(1);
            }
        }
    }

    let file = FutureFile {
        schema: FUTURE_SCHEMA.into(),
        generated_by: format!("flux-skyskraber {} · skyskraber_future", env!("CARGO_PKG_VERSION")),
        provenance: "Every number is folded from a chronos lifetime (flux-skyskraber life::run_life). \
                     Each lifetime was refused unless its days.jsonl BLAKE3 matched its manifest, its days ran \
                     0..N without a gap, and its BLAKE3 head chain ended at the manifest head shown per scenario."
            .into(),
        scenarios,
    };
    if let Err(e) = future::write_atomic(&out, &file) {
        eprintln!("✗ write {}: {e}", out.display());
        std::process::exit(1);
    }
    let bytes = std::fs::metadata(&out).map(|m| m.len()).unwrap_or(0);
    eprintln!("wrote {} ({} bytes, {} scenarios)", out.display(), bytes, file.scenarios.len());
}
