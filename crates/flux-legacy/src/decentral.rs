//! decentral.rs — flux-legacy WARD: **how many producers actually make this chain's blocks?** (live)
//!
//! A count of configured producers says nothing; a chain with a second "validator" that never lands a
//! block is still a one-producer chain. This reads what the blocks themselves say: who signed each of
//! the last N, how evenly, how many carry a countersignature, and whether a second node holds the same
//! chain at the same heights. Read-only, one HTTP route per block, gently paced for a production node.
//!
//! Numbers it reports, in plain terms:
//!   * effective producers: e^H over the block shares. 1.00 = one producer, 2.00 = two equal ones.
//!     90/10 reads about 1.38, which is the honest answer: that is mostly one producer.
//!   * Nakamoto coefficient: the fewest producers that together made more than half of the window.
//!   * longest run: most consecutive blocks from one producer.
//!
//! Compare only at equal height. Two nodes sampled at different tips legitimately disagree, so a fork
//! is only ever called from blocks at the same height on both sides.
//!
//! Producer identity is `header.producer_public_key`, the key that signs, never `header.proposer`:
//! on Quillon the two are different values on every block.

use crate::referee::raw_u128;
use serde::Serialize;
use std::collections::BTreeMap;
use std::time::Duration;

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct BlockFact {
    pub height: u64,
    pub producer: String,
    pub prev_hash: String,
    pub state_root: String,
    pub coinbase: String,
    pub solutions: usize,
    pub signatures: usize,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Share {
    pub producer: String,
    pub blocks: u64,
    pub pct: f64,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Stats {
    pub blocks: u64,
    pub shares: Vec<Share>,
    pub entropy_bits: f64,
    pub effective_producers: f64,
    pub nakamoto: u32,
    pub longest_run: u64,
    pub countersigned_blocks: u64,
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
pub enum Verdict {
    /// Every block in the window came from one key.
    SoleProducer,
    /// More than one producer, but one still makes more than half.
    Concentrated,
    /// No producer makes more than half.
    Shared,
    /// Nothing could be read.
    Unreadable,
}

/// One height compared on two nodes.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct PeerCompare {
    pub peer: String,
    pub peer_tip: Option<u64>,
    pub compared: u64,
    pub same_block: u64,
    /// Heights where the two nodes hold DIFFERENT blocks: a fork.
    pub fork_heights: Vec<u64>,
    /// Same block, but the state root differs: impossible unless a block differs. Listed if it happens.
    pub unreadable: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct Report {
    pub node: String,
    pub tip: u64,
    pub from: u64,
    pub missing: u64,
    pub stats: Stats,
    pub verdict: Verdict,
    pub peers: Vec<PeerCompare>,
    pub producer_set: Option<serde_json::Value>,
}

/// Pure arithmetic over a window of blocks.
pub fn analyze(blocks: &[BlockFact]) -> Stats {
    let mut counts: BTreeMap<&str, u64> = BTreeMap::new();
    let mut longest = 0u64;
    let mut run = 0u64;
    let mut last: Option<&str> = None;
    let mut countersigned = 0u64;
    for b in blocks {
        *counts.entry(b.producer.as_str()).or_insert(0) += 1;
        if last == Some(b.producer.as_str()) {
            run += 1;
        } else {
            run = 1;
            last = Some(b.producer.as_str());
        }
        longest = longest.max(run);
        if b.signatures > 1 {
            countersigned += 1;
        }
    }
    let total = blocks.len() as u64;
    let mut shares: Vec<Share> = counts
        .iter()
        .map(|(p, n)| Share {
            producer: p.to_string(),
            blocks: *n,
            pct: if total == 0 { 0.0 } else { 100.0 * *n as f64 / total as f64 },
        })
        .collect();
    shares.sort_by(|a, b| b.blocks.cmp(&a.blocks).then(a.producer.cmp(&b.producer)));
    let entropy: f64 = shares
        .iter()
        .map(|s| {
            let p = s.blocks as f64 / total.max(1) as f64;
            if p > 0.0 { -p * p.log2() } else { 0.0 }
        })
        .sum();
    let mut acc = 0u64;
    let mut nakamoto = 0u32;
    for s in &shares {
        if acc * 2 > total {
            break;
        }
        acc += s.blocks;
        nakamoto += 1;
    }
    Stats {
        blocks: total,
        shares,
        entropy_bits: entropy,
        effective_producers: 2f64.powf(entropy),
        nakamoto,
        longest_run: longest,
        countersigned_blocks: countersigned,
    }
}

pub fn verdict(s: &Stats) -> Verdict {
    match s.shares.len() {
        0 => Verdict::Unreadable,
        1 => Verdict::SoleProducer,
        _ if s.nakamoto <= 1 => Verdict::Concentrated,
        _ => Verdict::Shared,
    }
}

/// Compare two nodes' facts at the heights both hold. Pure, so it can be tested without a network.
pub fn compare(peer: &str, peer_tip: Option<u64>, mine: &[BlockFact], theirs: &[Option<BlockFact>]) -> PeerCompare {
    let mut out = PeerCompare {
        peer: peer.to_string(),
        peer_tip,
        compared: 0,
        same_block: 0,
        fork_heights: Vec::new(),
        unreadable: 0,
    };
    for (m, t) in mine.iter().zip(theirs.iter()) {
        match t {
            None => out.unreadable += 1,
            Some(t) if t.height != m.height => out.unreadable += 1,
            Some(t) => {
                out.compared += 1;
                let same = t.producer == m.producer
                    && t.prev_hash == m.prev_hash
                    && t.state_root == m.state_root
                    && t.coinbase == m.coinbase;
                if same {
                    out.same_block += 1;
                } else {
                    out.fork_heights.push(m.height);
                }
            }
        }
    }
    out
}

fn hex_of(v: &serde_json::Value) -> String {
    match v.as_array() {
        Some(a) => a.iter().map(|b| format!("{:02x}", b.as_u64().unwrap_or(0))).collect(),
        None => v.as_str().unwrap_or("").to_string(),
    }
}

/// Parse one `/api/v1/blocks/<h>` reply.
pub fn parse_block(body: &str) -> Result<BlockFact, String> {
    let v: serde_json::Value = serde_json::from_str(body).map_err(|e| e.to_string())?;
    let b = &v["data"];
    if !b.is_object() {
        return Err("no block in reply".into());
    }
    let h = &b["header"];
    Ok(BlockFact {
        height: h["height"].as_u64().ok_or("no height")?,
        producer: hex_of(&h["producer_public_key"]),
        prev_hash: hex_of(&h["prev_block_hash"]),
        state_root: hex_of(&h["state_root"]),
        // exact: serde_json would round a 24-decimal amount through f64
        coinbase: raw_u128(body, "total_coinbase_reward").map(|x| x.to_string()).unwrap_or_default(),
        solutions: b["mining_solutions"].as_array().map(|a| a.len()).unwrap_or(0),
        signatures: b["quantum_metadata"]["spectral_signatures"].as_array().map(|a| a.len()).unwrap_or(0),
    })
}

fn client() -> Result<reqwest::blocking::Client, String> {
    reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()
        .map_err(|e| e.to_string())
}

fn get_block(c: &reqwest::blocking::Client, node: &str, h: u64) -> Result<BlockFact, String> {
    let url = format!("{}/api/v1/blocks/{}", node.trim_end_matches('/'), h);
    let body = c.get(&url).send().and_then(|r| r.text()).map_err(|e| format!("{url}: {e}"))?;
    parse_block(&body)
}

/// The node's contiguous tip, as its own integrity route reports it.
fn get_tip(c: &reqwest::blocking::Client, node: &str) -> Result<u64, String> {
    let url = format!("{}/api/v1/integrity/compare", node.trim_end_matches('/'));
    let body = c.get(&url).send().and_then(|r| r.text()).map_err(|e| format!("{url}: {e}"))?;
    let v: serde_json::Value = serde_json::from_str(&body).map_err(|e| format!("{url}: {e}"))?;
    v["data"]["height"].as_u64().ok_or_else(|| format!("{url}: no height"))
}

/// Read a window from `node`, compare `compare_n` of its newest heights with each peer.
pub fn run(node: &str, peers: &[String], window: u64, compare_n: u64, pause_ms: u64) -> Result<Report, String> {
    let c = client()?;
    let tip = get_tip(&c, node)?;
    let from = tip.saturating_sub(window.saturating_sub(1));
    let mut blocks = Vec::new();
    let mut missing = 0;
    for h in from..=tip {
        match get_block(&c, node, h) {
            Ok(b) => blocks.push(b),
            Err(_) => missing += 1,
        }
        if pause_ms > 0 {
            std::thread::sleep(Duration::from_millis(pause_ms));
        }
    }
    let stats = analyze(&blocks);
    let v = verdict(&stats);
    let mut peer_reports = Vec::new();
    for p in peers {
        let peer_tip = get_tip(&c, p).ok();
        // Equal heights only: the newest `compare_n` blocks this node holds AND the peer has reached.
        let top = peer_tip.map(|t| t.min(tip)).unwrap_or(0);
        let mine: Vec<BlockFact> = blocks
            .iter()
            .filter(|b| b.height <= top)
            .rev()
            .take(compare_n as usize)
            .cloned()
            .collect();
        let theirs: Vec<Option<BlockFact>> = mine.iter().map(|m| get_block(&c, p, m.height).ok()).collect();
        peer_reports.push(compare(p, peer_tip, &mine, &theirs));
    }
    let set_url = format!("{}/api/v1/integrity/producers", node.trim_end_matches('/'));
    let producer_set = c
        .get(&set_url)
        .send()
        .ok()
        .and_then(|r| r.text().ok())
        .and_then(|b| serde_json::from_str::<serde_json::Value>(&b).ok())
        .filter(|v| v.get("configured").is_some());
    Ok(Report { node: node.to_string(), tip, from, missing, stats, verdict: v, peers: peer_reports, producer_set })
}

pub fn render(r: &Report) -> String {
    let s = &r.stats;
    let mut o = format!(
        "⚖️  DECENTRALIZATION METER — {}\n   window {}..{} ({} blocks read, {} unreadable)\n\n",
        r.node, r.from, r.tip, s.blocks, r.missing
    );
    o.push_str(&format!(
        "   verdict: {}\n   effective producers {:.2} · Nakamoto coefficient {} · longest run by one producer {} · countersigned blocks {}\n\n",
        match r.verdict {
            Verdict::SoleProducer => "🔴 SOLE PRODUCER: every block in this window came from one key",
            Verdict::Concentrated => "⚠️  CONCENTRATED: more than one producer, but one makes over half the blocks",
            Verdict::Shared => "✅ SHARED: no single producer makes more than half the blocks",
            Verdict::Unreadable => "❔ UNREADABLE: no blocks could be read",
        },
        s.effective_producers, s.nakamoto, s.longest_run, s.countersigned_blocks
    ));
    for sh in &s.shares {
        let short = if sh.producer.len() > 16 { &sh.producer[..16] } else { sh.producer.as_str() };
        let bar = "█".repeat((sh.pct / 2.5).round() as usize);
        o.push_str(&format!("   {short:<16} {:>6} blocks {:>6.1} %  {bar}\n", sh.blocks, sh.pct));
    }
    for p in &r.peers {
        o.push_str(&format!(
            "\n   vs {}: tip {}, compared {} equal heights, {} same block, {} FORKED{}\n",
            p.peer,
            p.peer_tip.map(|t| t.to_string()).unwrap_or_else(|| "unreachable".into()),
            p.compared,
            p.same_block,
            p.fork_heights.len(),
            if p.unreadable > 0 { format!(", {} unreadable", p.unreadable) } else { String::new() },
        ));
        if !p.fork_heights.is_empty() {
            let shown: Vec<String> = p.fork_heights.iter().take(10).map(|h| h.to_string()).collect();
            o.push_str(&format!("   🔴 different blocks at heights: {}\n", shown.join(", ")));
        }
    }
    if let Some(ps) = &r.producer_set {
        o.push_str(&format!(
            "\n   producer set on this node: {}\n",
            if ps["configured"].as_bool() == Some(true) {
                format!(
                    "activation {} · countersigned as anchor {} · refused {} · conflicts {}",
                    ps["activation_height"],
                    ps["as_anchor"]["countersigned"],
                    ps["as_anchor"]["refused"],
                    ps["conflicts"],
                )
            } else {
                "not configured".to_string()
            }
        ));
    }
    o
}

/// Exit code: 0 shared, 1 concentrated or sole, 2 unreadable, 3 forked (the one that matters most).
pub fn exit_code(r: &Report) -> i32 {
    if r.peers.iter().any(|p| !p.fork_heights.is_empty()) {
        return 3;
    }
    match r.verdict {
        Verdict::Shared => 0,
        Verdict::Concentrated | Verdict::SoleProducer => 1,
        Verdict::Unreadable => 2,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn b(h: u64, p: &str, sigs: usize) -> BlockFact {
        BlockFact {
            height: h,
            producer: p.into(),
            prev_hash: format!("p{h}"),
            state_root: format!("r{h}"),
            coinbase: "100".into(),
            solutions: 1,
            signatures: sigs,
        }
    }

    #[test]
    fn one_producer_reads_as_one() {
        let w: Vec<_> = (0..100).map(|h| b(h, "a", 1)).collect();
        let s = analyze(&w);
        assert!((s.effective_producers - 1.0).abs() < 1e-9);
        assert_eq!(s.nakamoto, 1);
        assert_eq!(s.longest_run, 100);
        assert_eq!(verdict(&s), Verdict::SoleProducer);
    }

    #[test]
    fn two_equal_producers_read_as_two() {
        let w: Vec<_> = (0..100).map(|h| b(h, if h % 2 == 0 { "a" } else { "b" }, if h % 2 == 0 { 1 } else { 2 })).collect();
        let s = analyze(&w);
        assert!((s.effective_producers - 2.0).abs() < 1e-9);
        assert_eq!(s.nakamoto, 2, "50 % is not MORE than half: it takes both");
        assert_eq!(s.longest_run, 1);
        assert_eq!(s.countersigned_blocks, 50);
        assert_eq!(verdict(&s), Verdict::Shared);
    }

    #[test]
    fn ninety_ten_is_called_what_it_is() {
        let w: Vec<_> = (0..100).map(|h| b(h, if h < 90 { "a" } else { "b" }, 1)).collect();
        let s = analyze(&w);
        assert!(s.effective_producers > 1.3 && s.effective_producers < 1.45, "{}", s.effective_producers);
        assert_eq!(s.nakamoto, 1);
        assert_eq!(verdict(&s), Verdict::Concentrated);
    }

    #[test]
    fn empty_window_is_unreadable_not_healthy() {
        let s = analyze(&[]);
        assert_eq!(verdict(&s), Verdict::Unreadable);
    }

    #[test]
    fn compare_calls_a_fork_only_on_a_real_difference() {
        let mine = vec![b(10, "a", 1), b(11, "a", 1), b(12, "b", 2)];
        let same: Vec<_> = mine.iter().cloned().map(Some).collect();
        let c = compare("p", Some(12), &mine, &same);
        assert_eq!((c.compared, c.same_block, c.fork_heights.len()), (3, 3, 0));
        let mut other = same.clone();
        other[1].as_mut().unwrap().state_root = "different".into();
        let c = compare("p", Some(12), &mine, &other);
        assert_eq!(c.fork_heights, vec![11]);
        // a peer that could not serve a height is unreadable, not a fork
        let mut gap = same.clone();
        gap[2] = None;
        let c = compare("p", Some(12), &mine, &gap);
        assert_eq!((c.compared, c.unreadable, c.fork_heights.len()), (2, 1, 0));
        // a wrong-height reply is never compared as if it were the same height
        let mut off = same.clone();
        off[0].as_mut().unwrap().height = 99;
        let c = compare("p", Some(12), &mine, &off);
        assert_eq!((c.compared, c.unreadable, c.fork_heights.len()), (2, 1, 0));
    }

    #[test]
    fn parses_a_real_block_shape() {
        let body = r#"{"success":true,"data":{"header":{"height":24600000,"producer_public_key":[205,249],"prev_block_hash":[254,138],"state_root":[86,103],"total_coinbase_reward":193724818271382479568896},"mining_solutions":[{},{}],"quantum_metadata":{"spectral_signatures":[{},{}]}}}"#;
        let f = parse_block(body).unwrap();
        assert_eq!(f.height, 24600000);
        assert_eq!(f.producer, "cdf9");
        assert_eq!(f.coinbase, "193724818271382479568896", "exact, not through f64");
        assert_eq!(f.solutions, 2);
        assert_eq!(f.signatures, 2);
        assert!(parse_block(r#"{"success":false,"data":null}"#).is_err());
    }

    #[test]
    fn a_fork_outranks_everything_in_the_exit_code() {
        let w: Vec<_> = (0..4).map(|h| b(h, if h % 2 == 0 { "a" } else { "b" }, 1)).collect();
        let stats = analyze(&w);
        let mut r = Report {
            node: "n".into(),
            tip: 3,
            from: 0,
            missing: 0,
            verdict: verdict(&stats),
            stats,
            peers: vec![],
            producer_set: None,
        };
        assert_eq!(exit_code(&r), 0);
        r.peers.push(PeerCompare {
            peer: "p".into(),
            peer_tip: Some(3),
            compared: 4,
            same_block: 3,
            fork_heights: vec![2],
            unreadable: 0,
        });
        assert_eq!(exit_code(&r), 3);
    }
}
