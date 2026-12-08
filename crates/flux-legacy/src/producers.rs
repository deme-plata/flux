//! producers.rs — flux-legacy WARD: **what stands between this node and a second block producer?**
//!
//! Born 2026-11-04 on Quillon, whose single producer on one box is its largest decentralization
//! problem. Size metrics cannot see this. It is a question about specific, checkable properties of
//! the code: can a losing block get paid, can a fork be undone, does every path that stores a block
//! go through one check, does anything judge a block from another producer? Each rule below asks one
//! such question of the source and answers with `file:line` evidence, so the list is a to-do list on
//! the way there and a regression guard once done.
//!
//! The rules were not guessed. Each one is something that went wrong on this chain, or that a reading
//! of its code showed would: a 29.6 B phantom-mint fork (R-PAY, R-UNDO), an enrollment feature nothing
//! ever called (R-DEAD), a dedup cache that would swallow a countersigned block (R-DEDUP).
//!
//! Static, text-based over a code mask (comments and strings blanked, except the `env` rule which reads
//! strings). `#[cfg(test)]` modules, `tests/`, `benches/`, `examples/` and `bin/` tools are skipped. A
//! rule that names a Quillon function will read `Absent` on another tree: that is a statement about the
//! rule, not the tree. The report says so.

use crate::money;
use serde::Serialize;
use std::path::Path;

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    /// A second producer would corrupt the chain, or could not work at all, until this is fixed.
    Blocker,
    /// Survivable, but it limits what a second producer can do or how far it can be trusted.
    Risk,
    /// A fact worth knowing, nothing to fix.
    Info,
    /// The property holds.
    Ok,
}

#[derive(Debug, Clone, Serialize)]
pub struct Finding {
    pub id: &'static str,
    pub level: Level,
    pub question: &'static str,
    pub answer: String,
    pub evidence: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ProducersReport {
    pub root: String,
    pub files_scanned: usize,
    pub blockers: usize,
    pub risks: usize,
    pub ok: usize,
    pub findings: Vec<Finding>,
}

struct Src {
    rel: String,
    /// Source with comments and strings blanked: what the compiler sees.
    code: Vec<u8>,
    /// The string literals only.
    strs: Vec<u8>,
}

fn line_of(src: &[u8], at: usize) -> usize {
    src[..at.min(src.len())].iter().filter(|b| **b == b'\n').count() + 1
}

fn hits(h: &[u8], needle: &str) -> Vec<usize> {
    let n = needle.as_bytes();
    let mut out = Vec::new();
    if n.is_empty() || h.len() < n.len() {
        return out;
    }
    let mut i = 0;
    while i + n.len() <= h.len() {
        if &h[i..i + n.len()] == n {
            out.push(i);
            i += n.len();
        } else {
            i += 1;
        }
    }
    out
}

struct Tree {
    files: Vec<Src>,
}

impl Tree {
    fn code_hits(&self, needle: &str) -> Vec<(usize, usize)> {
        let mut out = Vec::new();
        for (fi, f) in self.files.iter().enumerate() {
            for at in hits(&f.code, needle) {
                out.push((fi, at));
            }
        }
        out
    }
    fn string_hits(&self, needle: &str) -> Vec<(usize, usize)> {
        let mut out = Vec::new();
        for (fi, f) in self.files.iter().enumerate() {
            for at in hits(&f.strs, needle) {
                out.push((fi, at));
            }
        }
        out
    }
    fn loc(&self, fi: usize, at: usize) -> String {
        format!("{}:{}", self.files[fi].rel, line_of(&self.files[fi].code, at))
    }
    fn locs(&self, hs: &[(usize, usize)], max: usize) -> Vec<String> {
        let mut v: Vec<String> = hs.iter().take(max).map(|(f, a)| self.loc(*f, *a)).collect();
        if hs.len() > max {
            v.push(format!("… and {} more", hs.len() - max));
        }
        v
    }
    /// Does `needle` appear in the same file within `lines` lines around `at`?
    fn near(&self, fi: usize, at: usize, needle: &str, before: usize, after: usize) -> bool {
        let code = &self.files[fi].code;
        let line = line_of(code, at);
        hits(code, needle).iter().any(|p| {
            let l = line_of(code, *p);
            l + before >= line && l <= line + after
        })
    }
    /// The body of each `fn name` in the tree, as (file, start, end) over the code mask.
    fn fn_bodies(&self, name: &str) -> Vec<(usize, usize, usize)> {
        let mut out = Vec::new();
        for (fi, f) in self.files.iter().enumerate() {
            for span in money::find_fns(&f.code) {
                if span.name == name {
                    out.push((fi, span.open, span.close));
                }
            }
        }
        out
    }
    fn body_has(&self, b: (usize, usize, usize), needle: &str) -> bool {
        let (fi, s, e) = b;
        !hits(&self.files[fi].code[s..e.min(self.files[fi].code.len())], needle).is_empty()
    }
}

/// The functions that write a block into storage. Every path must end in one of these.
const BLOCK_SINKS: &[&str] = &[
    "save_qblock",
    "save_qblock_internal",
    "save_qblocks_batch_turbo",
    "save_qblocks_batch_internal",
];

fn run_rules(t: &Tree, money_report: Option<&money::MoneyReport>) -> Vec<Finding> {
    let mut out = Vec::new();
    let guard_present = !t.code_hits("producer_guard::").is_empty();

    // R-SWITCH: is there a mode that makes one node "the" producer?
    let sw = t.string_hits("Q_AUTHORITATIVE_STANDALONE");
    out.push(Finding {
        id: "R-SWITCH",
        level: Level::Info,
        question: "Is a node told it is the one producer?",
        answer: if sw.is_empty() {
            "No such switch found.".into()
        } else {
            format!(
                "Yes, {} reads of Q_AUTHORITATIVE_STANDALONE: that node ignores peer heights and never syncs. Fine for an anchor; it means no other node can ever lead it.",
                sw.len()
            )
        },
        evidence: t.locs(&sw, 6),
    });

    // R-PINS: how is a producer authorized?
    let pins = t.string_hits("Q_PRODUCER_DILITHIUM_PUBKEY_HEX");
    out.push(Finding {
        id: "R-PINS",
        level: Level::Info,
        question: "How does a node learn who may produce?",
        answer: if pins.is_empty() {
            "No pinned producer list found.".into()
        } else {
            "A pinned key list: adding a producer means changing the configuration of every verifying node. Followers on an older pin refuse the new producer's blocks, so a real activation needs a client release first.".into()
        },
        evidence: t.locs(&pins, 4),
    });

    // R-DEAD: enrollment that nothing calls.
    let defs = t.code_hits("fn save_producer_endorsement");
    let calls: Vec<_> = t
        .code_hits("save_producer_endorsement(")
        .into_iter()
        .chain(t.code_hits("load_producer_endorsements("))
        .filter(|(fi, at)| {
            // a definition line is not a caller
            let code = &t.files[*fi].code;
            let s = at.saturating_sub(10);
            hits(&code[s..*at], "fn ").is_empty()
        })
        .collect();
    if !defs.is_empty() {
        out.push(Finding {
            id: "R-DEAD",
            level: if calls.is_empty() { Level::Risk } else { Level::Ok },
            question: "Does the producer enrollment code actually run?",
            answer: if calls.is_empty() {
                "No. Endorsements can be saved and loaded, but nothing in the tree calls either. It is committed and dead, so enrollment is still by hand.".into()
            } else {
                format!("Yes, {} call sites.", calls.len())
            },
            evidence: if calls.is_empty() { t.locs(&defs, 2) } else { t.locs(&calls, 4) },
        });
    }

    // R-PAY: does a block that lost its height still get paid?
    let parallel = t.code_hits("save_dag_layer_block(");
    let mut paid = Vec::new();
    for (fi, at) in &parallel {
        let code = &t.files[*fi].code;
        let is_def = !hits(&code[at.saturating_sub(10)..*at], "fn ").is_empty();
        if is_def {
            continue;
        }
        let pays = t.near(*fi, *at, "process_block_mining_rewards", 0, 30);
        let guarded = t.near(*fi, *at, "producer_guard::active", 200, 0);
        if pays && !guarded {
            paid.push((*fi, *at));
        }
    }
    out.push(Finding {
        id: "R-PAY",
        level: if paid.is_empty() { Level::Ok } else { Level::Blocker },
        question: "If two blocks arrive for one height, is the loser paid too?",
        answer: if paid.is_empty() {
            "No path stores a parallel block and pays it without the guard in front.".into()
        } else {
            "Yes. The losing block is stored and its miners are credited, so every fork mints coins and each node's balances depend on which blocks it heard. This is how multiple producers ended in a phantom-mint fork.".into()
        },
        evidence: t.locs(&paid, 4),
    });

    // R-UNDO: can a fork be taken back?
    let undo = t.code_hits("perform_balance_reorg(");
    let disabled: Vec<_> = undo
        .iter()
        .filter(|(fi, at)| t.near(*fi, *at, "if false", 4, 0))
        .cloned()
        .collect();
    let one_final = !t.code_hits("fn check_saveable").is_empty();
    out.push(Finding {
        id: "R-UNDO",
        level: if !disabled.is_empty() && !one_final {
            Level::Blocker
        } else if !disabled.is_empty() {
            Level::Info
        } else {
            Level::Ok
        },
        question: "Can a fork be undone once blocks are applied?",
        answer: if disabled.is_empty() {
            "Balance correction after a fork is not disabled.".into()
        } else if one_final {
            "No (the correction is disabled because it zeroed balances), but the producer set never creates a fork to undo.".into()
        } else {
            "No. The balance correction is switched off, and nothing prevents a fork from forming. Producers must therefore never fork, so they must not race.".into()
        },
        evidence: t.locs(&disabled, 3),
    });

    // R-SINK: does every way of storing a block pass one check?
    let mut missing = Vec::new();
    let mut guarded = 0;
    for name in BLOCK_SINKS {
        for b in t.fn_bodies(name) {
            if t.body_has(b, "check_saveable") {
                guarded += 1;
            } else {
                missing.push((b.0, b.1));
            }
        }
    }
    out.push(Finding {
        id: "R-SINK",
        level: if missing.is_empty() && guarded > 0 { Level::Ok } else { Level::Blocker },
        question: "Does every function that stores a block check who made it?",
        answer: if missing.is_empty() && guarded > 0 {
            format!("Yes, all {guarded} block-storing functions call the check, so a path nobody remembered still cannot store a refused block.")
        } else {
            format!("No. {} of the block-storing functions store whatever they are handed. Guarding callers one by one misses paths: there are many.", missing.len())
        },
        evidence: t.locs(&missing, 6),
    });

    // R-MINT: does anything stop this node minting when it should not?
    let consumers: Vec<_> = t
        .code_hits("produce_blocks(")
        .into_iter()
        .filter(|(fi, at)| hits(&t.files[*fi].code[at.saturating_sub(10)..*at], "fn ").is_empty())
        .collect();
    let gated = t.fn_bodies("produce_blocks").iter().any(|b| t.body_has(*b, "mint_rule("));
    out.push(Finding {
        id: "R-MINT",
        level: if gated { Level::Ok } else { Level::Blocker },
        question: "Is minting gated at one point all its callers share?",
        answer: if gated {
            format!("Yes. {} callers of produce_blocks all pass through one rule inside it.", consumers.len())
        } else {
            format!(
                "No. {} callers of produce_blocks mint and save directly, each its own loop. A second node would mint on its own tip the moment it had work: a private fork.",
                consumers.len()
            )
        },
        evidence: t.locs(&consumers, 6),
    });

    // R-JUDGE: does anything compare another producer's block with this node's state?
    let judge = t.code_hits("judge_candidate(");
    out.push(Finding {
        id: "R-JUDGE",
        level: if judge.is_empty() { Level::Blocker } else { Level::Ok },
        question: "Does a block from another producer have to match this node's own state root and reward?",
        answer: if judge.is_empty() {
            "No. Nothing refuses a received block for its state root (shadow mode only logs) or bounds what it pays. A second producer with different balances, or one that pays itself, would be accepted.".into()
        } else {
            "Yes. A proposal must match the anchor's tip and state root exactly, and its reward is bounded by what recent blocks paid.".into()
        },
        evidence: t.locs(&judge, 3),
    });

    // R-DEDUP: would a second signature on the same block be thrown away?
    let mut dedup_ok = true;
    let mut dedup_ev = Vec::new();
    for (fi, at) in t.code_hits("seen_block_hashes.lock()") {
        let before = hits(&t.files[fi].code[..at], "producer_guard::verdict(");
        if before.is_empty() {
            dedup_ok = false;
            dedup_ev.push(t.loc(fi, at));
        }
    }
    if guard_present || !dedup_ok {
        out.push(Finding {
            id: "R-DEDUP",
            level: if dedup_ok { Level::Ok } else if guard_present { Level::Blocker } else { Level::Risk },
            question: "Does the hash dedup run after the producer check?",
            answer: if dedup_ok {
                "Yes. A countersigned copy has the same hash as its proposal, so the order matters and it is right.".into()
            } else {
                "No. A dedup keyed by block hash sees a countersigned copy as a duplicate of the proposal and drops it.".into()
            },
            evidence: dedup_ev,
        });
    }

    // R-HEADER: can consensus data be added to the block header?
    let positional = t.code_hits("bincode::serialize(&self.header)");
    out.push(Finding {
        id: "R-HEADER",
        level: Level::Info,
        question: "Can a new field be added to the block header?",
        answer: if positional.is_empty() {
            "The block hash does not appear to be positional bincode over the header.".into()
        } else {
            "No. The hash is positional bincode over the header, so a new field changes every historical hash. New proofs must travel in the body and be bound by signature, as a countersignature is.".into()
        },
        evidence: t.locs(&positional, 2),
    });

    // R-OFFCHAIN: money that moves outside blocks makes two honest producers disagree.
    if let Some(m) = money_report {
        let off: Vec<_> = m.roots.iter().filter(|r| !r.guarded).collect();
        let mut ev: Vec<String> = off.iter().take(10).map(|r| format!("{} ({}:{})", r.name, r.file, r.line)).collect();
        if off.len() > 10 {
            ev.push(format!("… and {} more", off.len() - 10));
        }
        out.push(Finding {
            id: "R-OFFCHAIN",
            level: if off.is_empty() { Level::Ok } else { Level::Risk },
            question: "Does all money move through blocks, so two honest nodes hold the same balances?",
            answer: if off.is_empty() {
                "Every balance writer found is on the paid-once block path.".into()
            } else {
                format!(
                    "No. {} entry points write balances outside the paid-once block path (name-based, some are false paths). Any that really runs on one node and not the other makes their state roots differ. With a judged proposal that is safe, but the second producer's blocks are refused until the books agree again.",
                    off.len()
                )
            },
            evidence: ev,
        });
    }
    out
}

fn tally(root: &str, files: usize, findings: Vec<Finding>) -> ProducersReport {
    let count = |l: Level| findings.iter().filter(|f| f.level == l).count();
    ProducersReport {
        root: root.to_string(),
        files_scanned: files,
        blockers: count(Level::Blocker),
        risks: count(Level::Risk),
        ok: count(Level::Ok),
        findings,
    }
}

fn load(rel: String, src: &str) -> Src {
    let (code, strs) = money::masks(src);
    Src { rel, code, strs }
}

/// Scan a tree. `with_money` also runs the money ward (slower) for the off-chain rule.
pub fn scan(root: &str, with_money: bool) -> ProducersReport {
    let base = Path::new(root);
    let mut files = Vec::new();
    for p in money::rs_files(base) {
        let rel = p.strip_prefix(base).unwrap_or(&p).to_string_lossy().to_string();
        if rel.contains("/src/bin/") {
            continue; // one-off tools do not run in the node
        }
        if let Ok(src) = std::fs::read_to_string(&p) {
            files.push(load(rel, &src));
        }
    }
    let m = with_money.then(|| money::scan(root, &money::MoneyConfig::default()));
    let n = files.len();
    tally(root, n, run_rules(&Tree { files }, m.as_ref()))
}

/// Scan in-memory sources (tests).
pub fn scan_sources(sources: &[(&str, &str)]) -> ProducersReport {
    let files: Vec<Src> = sources.iter().map(|(r, s)| load(r.to_string(), s)).collect();
    let n = files.len();
    tally("(memory)", n, run_rules(&Tree { files }, None))
}

pub fn render_text(r: &ProducersReport) -> String {
    let mut s = String::new();
    s.push_str(&format!(
        "🤝 PRODUCER WARD — what stands between this node and a second block producer?   ({})\n   {} files · {} BLOCKERS · {} risks · {} hold\n\n",
        r.root, r.files_scanned, r.blockers, r.risks, r.ok
    ));
    let mut sorted: Vec<&Finding> = r.findings.iter().collect();
    sorted.sort_by_key(|f| f.level);
    for f in sorted {
        let mark = match f.level {
            Level::Blocker => "🔴 BLOCKER",
            Level::Risk => "⚠️  risk   ",
            Level::Info => "ℹ️  fact   ",
            Level::Ok => "✅ holds  ",
        };
        s.push_str(&format!("{mark} {:<11} {}\n", f.id, f.question));
        s.push_str(&format!("              {}\n", f.answer));
        for e in &f.evidence {
            s.push_str(&format!("                · {e}\n"));
        }
        s.push('\n');
    }
    s.push_str("Static and text-based: comments and strings are masked, tests and tools skipped; a rule names Quillon's functions.\n");
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    fn level(r: &ProducersReport, id: &str) -> Option<Level> {
        r.findings.iter().find(|f| f.id == id).map(|f| f.level)
    }

    const TODAY: &str = r#"
        fn receive() {
            if let Err(e) = storage.save_dag_layer_block(&block).await { warn(); } else {
                match engine.process_block_mining_rewards(storage, &block).await { Ok(_) => {} }
            }
            if false {
                perform_balance_reorg(a, b).await;
            }
            let mut seen = seen_block_hashes.lock().await;
        }
        pub async fn save_qblock(&self, block: &QBlock) -> Result<()> { self.put(block) }
        pub async fn produce_blocks(&self) -> Vec<u8> { Vec::new() }
        fn loop_a() { pool.produce_blocks().await; }
        fn loop_b() { pool.produce_blocks().await; }
    "#;

    const FIXED: &str = r#"
        fn receive() {
            let v = q_storage::producer_guard::verdict(&block);
            let mut seen = seen_block_hashes.lock().await;
            if q_storage::producer_guard::active(h) { return; }
            if let Err(e) = storage.save_dag_layer_block(&block).await { warn(); } else {
                match engine.process_block_mining_rewards(storage, &block).await { Ok(_) => {} }
            }
            if false {
                perform_balance_reorg(a, b).await;
            }
        }
        pub async fn save_qblock(&self, block: &QBlock) -> Result<()> {
            crate::producer_guard::check_saveable(block)?;
            self.put(block)
        }
        pub fn check_saveable(b: &QBlock) -> Result<()> { Ok(()) }
        pub async fn produce_blocks(&self) -> Vec<u8> { if q_storage::producer_guard::mint_rule(n) == x { } Vec::new() }
        fn loop_a() { pool.produce_blocks().await; }
        fn judge() { set.judge_candidate(&c)?; }
    "#;

    #[test]
    fn todays_shape_reads_as_blocked() {
        let r = scan_sources(&[("a.rs", TODAY)]);
        for id in ["R-PAY", "R-UNDO", "R-SINK", "R-MINT", "R-JUDGE"] {
            assert_eq!(level(&r, id), Some(Level::Blocker), "{id} must be a blocker: {r:#?}");
        }
        assert!(r.blockers >= 5);
    }

    #[test]
    fn the_fixed_shape_has_no_blockers() {
        let r = scan_sources(&[("a.rs", FIXED)]);
        assert_eq!(r.blockers, 0, "{}", render_text(&r));
        assert_eq!(level(&r, "R-PAY"), Some(Level::Ok));
        assert_eq!(level(&r, "R-SINK"), Some(Level::Ok));
        assert_eq!(level(&r, "R-MINT"), Some(Level::Ok));
        assert_eq!(level(&r, "R-DEDUP"), Some(Level::Ok));
        assert_eq!(level(&r, "R-UNDO"), Some(Level::Info), "still cannot undo, and that stays visible");
    }

    #[test]
    fn a_comment_or_string_cannot_satisfy_a_rule() {
        let fake = r#"
            // check_saveable(block) would go here, and judge_candidate( too
            pub async fn save_qblock(&self, block: &QBlock) -> Result<()> {
                let _ = "check_saveable(block)";
                self.put(block)
            }
        "#;
        let r = scan_sources(&[("a.rs", fake)]);
        assert_eq!(level(&r, "R-SINK"), Some(Level::Blocker));
        assert_eq!(level(&r, "R-JUDGE"), Some(Level::Blocker));
    }

    #[test]
    fn a_dedup_above_the_check_is_caught() {
        let wrong = r#"
            fn receive() {
                let mut seen = seen_block_hashes.lock().await;
                let v = q_storage::producer_guard::verdict(&block);
            }
        "#;
        let r = scan_sources(&[("a.rs", wrong)]);
        assert_eq!(level(&r, "R-DEDUP"), Some(Level::Blocker));
    }

    #[test]
    fn dead_enrollment_is_named() {
        let src = "pub async fn save_producer_endorsement(&self) -> Result<()> { Ok(()) }\npub async fn load_producer_endorsements(&self) -> Result<()> { Ok(()) }";
        let r = scan_sources(&[("a.rs", src)]);
        assert_eq!(level(&r, "R-DEAD"), Some(Level::Risk), "{r:#?}");
        let called = format!("{src}\nfn boot() {{ s.load_producer_endorsements().await; }}");
        let r = scan_sources(&[("a.rs", called.as_str())]);
        assert_eq!(level(&r, "R-DEAD"), Some(Level::Ok));
    }
}
