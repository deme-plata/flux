//! SUPPLY — read-only accounting of a Quillon Graph database COPY, from the text `ldb` prints.
//!
//! Why: on 2026-12-01 the live node's wallets held 6,265,754 QUG while the time-based schedule had released
//! about 2.07 M. `referee` showed that supply grows by exactly the headers' coinbase today, so the excess is
//! historical. Dating it needs the balances inside old database copies (2026-06-03, 07-11, 09-26). flux-legacy
//! has no RocksDB dependency and should not get one: `ldb` (RocksDB's own tool, opened with `--secondary_path`,
//! which never writes into the copy) prints the keys, and this module does the accounting.
//!
//! Decoding mirrors the node exactly (`q-storage/src/lib.rs` `load_wallet_balances`, live source 114v):
//!   key   = "wallet_balance_" + 64 hex chars (a 32-byte address; anything else is skipped);
//!   value = 16 bytes little-endian u128 in 10^-24 QUG, or 8 bytes little-endian u64 × 10^16 (legacy);
//!           any other length is skipped, as the node skips it.
//! The root mirrors `q-storage/src/balance_root.rs` (spec BAL-001, which mainnet headers commit to):
//!   drop zero balances; sort by raw address; leaf = BLAKE3(address ‖ amount u128 big-endian);
//!   root = BLAKE3("balance_root_v1" ‖ leaf_0 ‖ leaf_1 ‖ …); no non-zero balance → 32 zero bytes.
//! A header commits the balances BEFORE its own block: the root of a copy whose tip is H equals the
//! `state_root` of header H+1 (measured on production 2026-10-01, noted in balance_root.rs).
//!
//! Usage: `flux-legacy supply <scan.txt> [--against <older-scan.txt>] [--top N] [--json]`
//! where scan.txt = `ldb --db=<COPY> --secondary_path=<DIR> --column_family=manifest scan
//!                    --from=wallet_balance_ --to=wallet_balancf --value_hex`.

use serde::Serialize;
use std::collections::BTreeMap;

/// One QUG = 10^24 base units.
pub const UNITS_PER_QUG: u128 = 1_000_000_000_000_000_000_000_000;
/// A legacy 8-byte value is stored in 10^-8 QUG; the node multiplies it by 10^16.
pub const LEGACY_FACTOR: u128 = 10_000_000_000_000_000;
/// The whole 21 M QUG cap in base units. One honest wallet can never hold more than this, so a larger value is
/// corrupt or phantom: it is listed as implausible and kept OUT of the totals (it would overflow them), but it
/// stays IN the root, because the header root commits to whatever is stored.
pub const CAP_UNITS: u128 = 21_000_000 * UNITS_PER_QUG;

#[derive(Debug, Clone, Default, Serialize)]
pub struct Census {
    /// Every decodable wallet, keyed by raw address (BTreeMap = sorted by address, as the root needs).
    #[serde(skip)]
    pub wallets: BTreeMap<[u8; 32], u128>,
    /// Exact sum of all decoded balances, base units.
    pub total_units: String,
    pub total_qug: String,
    pub nonzero: usize,
    pub zero: usize,
    /// Values stored in the old 8-byte format (decoded × 10^16, as the node does).
    pub legacy8: usize,
    /// Lines that were not a wallet_balance_ key with a decodable value (skipped, as the node skips them).
    pub skipped: usize,
    /// The same address seen twice (should never happen in a scan; the later value wins, as in a map).
    pub duplicates: usize,
    /// Balances above the whole 21 M cap (counted in the root, not in the total), and their wallets.
    pub implausible: usize,
    pub implausible_wallets: Vec<String>,
    /// balance_root_v1 of the non-zero set, lowercase hex.
    pub root_v1: String,
}

fn hex_val(c: u8) -> Option<u8> {
    match c {
        b'0'..=b'9' => Some(c - b'0'),
        b'a'..=b'f' => Some(c - b'a' + 10),
        b'A'..=b'F' => Some(c - b'A' + 10),
        _ => None,
    }
}

/// Decode a hex string (an optional "0x" prefix allowed). None on odd length or a non-hex char.
pub fn hex_decode(s: &str) -> Option<Vec<u8>> {
    let s = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")).unwrap_or(s);
    let b = s.as_bytes();
    if b.len() % 2 != 0 {
        return None;
    }
    b.chunks(2).map(|p| Some(hex_val(p[0])? << 4 | hex_val(p[1])?)).collect()
}

pub fn hex_encode(b: &[u8]) -> String {
    const H: &[u8; 16] = b"0123456789abcdef";
    let mut s = String::with_capacity(b.len() * 2);
    for x in b {
        s.push(H[(x >> 4) as usize] as char);
        s.push(H[(x & 15) as usize] as char);
    }
    s
}

/// `units` as an exact decimal QUG string with all 24 decimals.
pub fn qug_exact(units: u128) -> String {
    format!("{}.{:024}", units / UNITS_PER_QUG, units % UNITS_PER_QUG)
}

/// Signed variant for differences.
pub fn qug_exact_signed(units: i128) -> String {
    let sign = if units < 0 { "-" } else { "" };
    format!("{sign}{}", qug_exact(units.unsigned_abs()))
}

/// Split one `ldb scan` line into (key bytes, value bytes). Accepts `key : value` and `key ==> value`;
/// a key printed as hex (`--key_hex`, starts with 0x) is decoded back to bytes.
fn split_line(line: &str) -> Option<(Vec<u8>, Vec<u8>)> {
    let line = line.trim();
    let (k, v) = line.split_once(" : ").or_else(|| line.split_once(" ==> "))?;
    let k = k.trim();
    let key = if k.starts_with("0x") || k.starts_with("0X") { hex_decode(k)? } else { k.as_bytes().to_vec() };
    let value = hex_decode(v.trim())?;
    Some((key, value))
}

/// Decode one wallet entry exactly as `load_wallet_balances` does. None = the node would skip it.
pub fn decode_entry(key: &[u8], value: &[u8]) -> Option<([u8; 32], u128, bool)> {
    let key = std::str::from_utf8(key).ok()?;
    let hex_addr = key.strip_prefix("wallet_balance_")?;
    let addr_bytes = hex_decode(hex_addr)?;
    let addr: [u8; 32] = addr_bytes.try_into().ok()?;
    match value.len() {
        16 => Some((addr, u128::from_le_bytes(value.try_into().ok()?), false)),
        8 => {
            let legacy = u64::from_le_bytes(value.try_into().ok()?);
            Some((addr, (legacy as u128) * LEGACY_FACTOR, true))
        }
        _ => None,
    }
}

/// balance_root_v1 over a sorted map (BAL-001). Zero balances are dropped.
pub fn root_v1(wallets: &BTreeMap<[u8; 32], u128>) -> [u8; 32] {
    let mut any = false;
    let mut root = blake3::Hasher::new();
    root.update(b"balance_root_v1");
    for (addr, amount) in wallets {
        if *amount == 0 {
            continue;
        }
        any = true;
        let mut leaf = blake3::Hasher::new();
        leaf.update(addr);
        leaf.update(&amount.to_be_bytes());
        root.update(leaf.finalize().as_bytes());
    }
    if any { *root.finalize().as_bytes() } else { [0u8; 32] }
}

/// Parse the whole text of an `ldb scan --value_hex` run over the wallet_balance_ range.
pub fn parse(text: &str) -> Census {
    let mut c = Census::default();
    for line in text.lines() {
        if line.trim().is_empty() {
            continue;
        }
        let Some((k, v)) = split_line(line) else { c.skipped += 1; continue };
        let Some((addr, amount, legacy)) = decode_entry(&k, &v) else { c.skipped += 1; continue };
        if legacy {
            c.legacy8 += 1;
        }
        if c.wallets.insert(addr, amount).is_some() {
            c.duplicates += 1;
        }
    }
    let total = total(&c);
    for (a, v) in &c.wallets {
        if *v > CAP_UNITS {
            c.implausible += 1;
            c.implausible_wallets.push(hex_encode(a));
        }
    }
    c.nonzero = c.wallets.values().filter(|a| **a > 0).count();
    c.zero = c.wallets.len() - c.nonzero;
    c.total_units = total.to_string();
    c.total_qug = qug_exact(total);
    c.root_v1 = hex_encode(&root_v1(&c.wallets));
    c
}

/// Exact total of a census in base units, over plausible balances (≤ the whole cap). With at most ~16 M
/// wallets of ≤ 2.1e31 each the sum stays below 2^128; `saturating_add` guards anything beyond that.
pub fn total(c: &Census) -> u128 {
    c.wallets.values().filter(|v| **v <= CAP_UNITS).fold(0u128, |acc, v| acc.saturating_add(*v))
}

/// after − before as i128 without wrapping (saturates at the i128 range).
fn delta(after: u128, before: u128) -> i128 {
    if after >= before {
        i128::try_from(after - before).unwrap_or(i128::MAX)
    } else {
        i128::try_from(before - after).map(|x| -x).unwrap_or(i128::MIN)
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Mover {
    pub wallet: String,
    pub before_qug: String,
    pub after_qug: String,
    pub delta_qug: String,
    #[serde(skip)]
    pub delta_units: i128,
}

#[derive(Debug, Clone, Serialize)]
pub struct Diff {
    pub before_total_qug: String,
    pub after_total_qug: String,
    pub net_qug: String,
    /// Sum of every increase, and of every decrease (as a positive number).
    pub gained_qug: String,
    pub lost_qug: String,
    pub wallets_new: usize,
    pub wallets_gone: usize,
    pub wallets_up: usize,
    pub wallets_down: usize,
    pub wallets_same: usize,
    /// Largest increases first (then largest decreases), at most `top` of each.
    pub top_gainers: Vec<Mover>,
    pub top_losers: Vec<Mover>,
}

/// Per-wallet difference `before → after` (exact; amounts are < 2^127, so i128 cannot overflow).
pub fn diff(before: &Census, after: &Census, top: usize) -> Diff {
    let mut keys: Vec<&[u8; 32]> = before.wallets.keys().chain(after.wallets.keys()).collect();
    keys.sort();
    keys.dedup();
    let (mut gained, mut lost) = (0u128, 0u128);
    let (mut new, mut gone, mut up, mut down, mut same) = (0, 0, 0, 0, 0);
    let mut movers: Vec<Mover> = Vec::new();
    for k in keys {
        let b = before.wallets.get(k).copied();
        let a = after.wallets.get(k).copied();
        let (bv, av) = (b.unwrap_or(0), a.unwrap_or(0));
        match (b, a) {
            (None, Some(_)) => new += 1,
            (Some(_), None) => gone += 1,
            _ => {}
        }
        let plausible = av <= CAP_UNITS && bv <= CAP_UNITS;
        if av > bv {
            up += 1;
            if plausible { gained = gained.saturating_add(av - bv); }
        } else if bv > av {
            down += 1;
            if plausible { lost = lost.saturating_add(bv - av); }
        } else {
            same += 1;
            continue;
        }
        let d = delta(av, bv);
        movers.push(Mover {
            wallet: hex_encode(k),
            before_qug: qug_exact(bv),
            after_qug: qug_exact(av),
            delta_qug: qug_exact_signed(d),
            delta_units: d,
        });
    }
    let mut gainers: Vec<Mover> = movers.iter().filter(|m| m.delta_units > 0).cloned().collect();
    gainers.sort_by(|x, y| y.delta_units.cmp(&x.delta_units));
    gainers.truncate(top);
    let mut losers: Vec<Mover> = movers.iter().filter(|m| m.delta_units < 0).cloned().collect();
    losers.sort_by(|x, y| x.delta_units.cmp(&y.delta_units));
    losers.truncate(top);
    let (bt, at) = (total(before), total(after));
    Diff {
        before_total_qug: qug_exact(bt),
        after_total_qug: qug_exact(at),
        net_qug: qug_exact_signed(delta(at, bt)),
        gained_qug: qug_exact(gained),
        lost_qug: qug_exact(lost),
        wallets_new: new,
        wallets_gone: gone,
        wallets_up: up,
        wallets_down: down,
        wallets_same: same,
        top_gainers: gainers,
        top_losers: losers,
    }
}

/// The `top` largest balances, largest first.
pub fn largest(c: &Census, top: usize) -> Vec<(String, String)> {
    let mut v: Vec<(&[u8; 32], &u128)> = c.wallets.iter().filter(|(_, a)| **a > 0).collect();
    v.sort_by(|x, y| y.1.cmp(x.1).then(x.0.cmp(y.0)));
    v.into_iter().take(top).map(|(k, a)| (hex_encode(k), qug_exact(*a))).collect()
}

/// Human-readable report for one census (and an optional diff against an older one).
pub fn render(c: &Census, top: usize, d: Option<&Diff>) -> String {
    let mut s = String::new();
    s.push_str(&format!(
        "💰 SUPPLY — {} wallets ({} non-zero, {} zero) · {} legacy 8-byte · {} skipped · {} duplicate\n",
        c.wallets.len(), c.nonzero, c.zero, c.legacy8, c.skipped, c.duplicates
    ));
    s.push_str(&format!("   total  {} QUG\n   root_v1 {}\n", c.total_qug, c.root_v1));
    if c.implausible > 0 {
        s.push_str(&format!(
            "   ⚠ {} balance(s) above the whole 21 M cap — in the root, NOT in the total: {}\n",
            c.implausible,
            c.implausible_wallets.join(", ")
        ));
    }
    s.push_str(&format!("   largest {top}:\n"));
    for (w, a) in largest(c, top) {
        s.push_str(&format!("     {w}  {a}\n"));
    }
    if let Some(d) = d {
        s.push_str(&format!(
            "\n🔀 AGAINST the older copy: {} → {} QUG, net {}\n   gained {} · lost {} · wallets new {} gone {} up {} down {} same {}\n",
            d.before_total_qug, d.after_total_qug, d.net_qug, d.gained_qug, d.lost_qug, d.wallets_new, d.wallets_gone,
            d.wallets_up, d.wallets_down, d.wallets_same
        ));
        s.push_str("   largest gains:\n");
        for m in &d.top_gainers {
            s.push_str(&format!("     {}  {} → {}  ({})\n", m.wallet, m.before_qug, m.after_qug, m.delta_qug));
        }
        s.push_str("   largest losses:\n");
        for m in &d.top_losers {
            s.push_str(&format!("     {}  {} → {}  ({})\n", m.wallet, m.before_qug, m.after_qug, m.delta_qug));
        }
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    fn addr(n: u8) -> [u8; 32] {
        let mut a = [0u8; 32];
        a[31] = n;
        a
    }
    fn line16(a: [u8; 32], v: u128) -> String {
        format!("wallet_balance_{} : 0x{}", hex_encode(&a), hex_encode(&v.to_le_bytes()))
    }

    #[test]
    fn decodes_16_byte_little_endian_as_the_node_does() {
        let c = parse(&line16(addr(1), 5 * UNITS_PER_QUG));
        assert_eq!(c.nonzero, 1);
        assert_eq!(c.total_qug, "5.000000000000000000000000");
    }

    #[test]
    fn decodes_8_byte_legacy_times_10_16() {
        let a = addr(2);
        let l = format!("wallet_balance_{} : 0x{}", hex_encode(&a), hex_encode(&300_000_000u64.to_le_bytes()));
        let c = parse(&l);
        assert_eq!(c.legacy8, 1);
        assert_eq!(c.wallets[&a], 300_000_000u128 * LEGACY_FACTOR); // 3 QUG
        assert_eq!(c.total_qug, "3.000000000000000000000000");
    }

    #[test]
    fn skips_what_the_node_skips() {
        let a = addr(3);
        let text = [
            format!("wallet_balance_{} : 0x0102", hex_encode(&a)),         // 2-byte value
            "wallet_balance_zz : 0x00000000000000000000000000000000".into(), // bad hex address
            format!("wallet_balance_{} : 0x{}", hex_encode(&[1u8; 31]), hex_encode(&1u128.to_le_bytes())), // 31-byte addr
            "total_minted_supply : 0x01".into(),                            // another key
            "garbage line".into(),
        ]
        .join("\n");
        let c = parse(&text);
        assert_eq!(c.wallets.len(), 0);
        assert_eq!(c.skipped, 5);
    }

    #[test]
    fn hex_keys_from_key_hex_are_accepted() {
        let a = addr(4);
        let key = format!("wallet_balance_{}", hex_encode(&a));
        let l = format!("0x{} ==> 0x{}", hex_encode(key.as_bytes()), hex_encode(&7u128.to_le_bytes()));
        let c = parse(&l);
        assert_eq!(c.wallets[&a], 7);
    }

    #[test]
    fn root_matches_the_bal_001_spec_written_out_by_hand() {
        // Same construction as q-storage/tests/integrity_guards_tests.rs, independently written.
        let entries = [(addr(9), 5u128), (addr(1), 7u128), (addr(3), u128::MAX), (addr(5), 0u128)];
        let text: String = entries.iter().map(|(a, v)| line16(*a, *v) + "\n").collect();
        let c = parse(&text);
        let mut sorted: Vec<_> = entries.iter().filter(|(_, v)| *v > 0).cloned().collect();
        sorted.sort_by_key(|(a, _)| *a);
        let mut root = blake3::Hasher::new();
        root.update(b"balance_root_v1");
        for (a, v) in sorted {
            let mut leaf = blake3::Hasher::new();
            leaf.update(&a);
            leaf.update(&v.to_be_bytes());
            root.update(leaf.finalize().as_bytes());
        }
        assert_eq!(c.root_v1, hex_encode(root.finalize().as_bytes()));
        assert_eq!(c.zero, 1);
        assert_eq!(c.implausible, 1); // u128::MAX is in the root above, but not in the total
        assert_eq!(total(&c), 12);
    }

    #[test]
    fn empty_or_all_zero_root_is_zero() {
        assert_eq!(parse("").root_v1, "0".repeat(64));
        assert_eq!(parse(&line16(addr(1), 0)).root_v1, "0".repeat(64));
    }

    #[test]
    fn root_does_not_depend_on_line_order() {
        let x = line16(addr(1), 10) + "\n" + &line16(addr(2), 20);
        let y = line16(addr(2), 20) + "\n" + &line16(addr(1), 10);
        assert_eq!(parse(&x).root_v1, parse(&y).root_v1);
        assert_ne!(parse(&x).root_v1, parse(&(line16(addr(1), 11) + "\n" + &line16(addr(2), 20))).root_v1);
    }

    #[test]
    fn diff_is_exact_and_counts_every_kind_of_move() {
        let before = parse(&[line16(addr(1), 100), line16(addr(2), 50), line16(addr(3), 7)].join("\n"));
        let after = parse(&[line16(addr(1), 130), line16(addr(2), 20), line16(addr(4), 9)].join("\n"));
        let d = diff(&before, &after, 5);
        assert_eq!((d.wallets_new, d.wallets_gone, d.wallets_up, d.wallets_down, d.wallets_same), (1, 1, 2, 2, 0));
        // gained = +30 (w1) + 9 (w4 new); lost = 30 (w2) + 7 (w3 gone)
        assert_eq!(d.gained_qug, qug_exact(39));
        assert_eq!(d.lost_qug, qug_exact(37));
        assert_eq!(d.net_qug, qug_exact_signed(2));
        assert_eq!(d.top_gainers[0].wallet, hex_encode(&addr(1)));
        assert_eq!(d.top_losers[0].wallet, hex_encode(&addr(2)));
    }

    #[test]
    fn duplicate_address_keeps_the_last_value_and_is_counted() {
        let c = parse(&[line16(addr(1), 5), line16(addr(1), 8)].join("\n"));
        assert_eq!(c.duplicates, 1);
        assert_eq!(total(&c), 8);
    }

    #[test]
    fn a_ceiling_balance_cannot_overflow_the_totals_or_the_diff() {
        let before = parse(&[line16(addr(1), u128::MAX), line16(addr(2), 10)].join("\n"));
        let after = parse(&[line16(addr(1), 5), line16(addr(2), 10)].join("\n"));
        assert_eq!(total(&before), 10);
        let d = diff(&before, &after, 5);
        assert_eq!(d.lost_qug, qug_exact(0)); // the implausible move is listed, not summed
        assert_eq!(d.top_losers[0].delta_units, i128::MIN);
        assert_eq!(d.net_qug, qug_exact_signed(5));
    }

    #[test]
    fn exact_decimal_formatting() {
        assert_eq!(qug_exact(1), "0.000000000000000000000001");
        assert_eq!(qug_exact_signed(-(UNITS_PER_QUG as i128) * 2), "-2.000000000000000000000000");
    }
}
