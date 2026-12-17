//! flux-guardian — a small command to watch the checks work.
//!
//!   flux-guardian demo                                  a short story: a robot answers, then someone cheats
//!   flux-guardian verify <file> <signature-file> <key>  is this file signed by this Ed25519 key?
//!   flux-guardian fingerprint <file>                    the fingerprint of a file
//!   flux-guardian list-digest <maker> <kind> <name>...  the one fingerprint of a list of names
//!
//! It reads files and prints. It contacts nothing and changes nothing.

use flux_guardian::{
    ed25519_public_hex, fingerprint, fingerprint_file, sign_ed25519, verify_all, verify_ed25519, verify_statement, ApprovedList, Ed25519, Entry,
    Expect, Item, PinnedKey, Statement,
};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let code = match args.first().map(String::as_str) {
        Some("demo") => demo(),
        Some("verify") if args.len() == 4 => verify(&args[1], &args[2], &args[3]),
        Some("fingerprint") if args.len() == 2 => match fingerprint_file(std::path::Path::new(&args[1])) {
            Ok(fp) => {
                println!("{fp}");
                0
            }
            Err(e) => {
                eprintln!("cannot read {}: {e}", args[1]);
                2
            }
        },
        Some("list-digest") if args.len() >= 4 => {
            let list = ApprovedList::from_names(&args[1], &args[2], &args[3..]);
            println!("{} names from {} ({}): {}", list.entries.len(), list.maker, list.kind, list.digest_hex());
            0
        }
        _ => {
            eprintln!("usage:\n  flux-guardian demo\n  flux-guardian verify <file> <signature-file> <key-hex>\n  flux-guardian fingerprint <file>\n  flux-guardian list-digest <maker> <kind> <name>...");
            2
        }
    };
    std::process::exit(code);
}

fn verify(file: &str, sig_file: &str, key_hex: &str) -> i32 {
    let body = match std::fs::read(file) {
        Ok(b) => b,
        Err(e) => {
            eprintln!("cannot read {file}: {e}");
            return 2;
        }
    };
    let sig = match std::fs::read_to_string(sig_file) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("cannot read {sig_file}: {e}");
            return 2;
        }
    };
    match verify_ed25519(&body, &sig, key_hex) {
        Ok(()) => {
            println!("SIGNED: {file} ({} bytes, {}) carries a valid signature from the key {key_hex}", body.len(), fingerprint(&body));
            0
        }
        Err(e) => {
            println!("REFUSED: {file}: {e}");
            1
        }
    }
}

/// Fixed seeds so the story prints the same every time. They sign nothing real.
const MAKER: [u8; 32] = [41u8; 32];
const SECOND: [u8; 32] = [42u8; 32];
const DEVICE: [u8; 32] = [43u8; 32];

fn say(ok: bool, what: &str, detail: &str) -> bool {
    println!("  {} {what}{}{detail}", if ok { "accepted " } else { "REFUSED  " }, if detail.is_empty() { "" } else { " — " });
    ok
}

fn demo() -> i32 {
    let build = b"the maker's own build of the robot's software";
    let software = ApprovedList {
        maker: "Maker".into(),
        kind: "software".into(),
        entries: vec![Entry { name: "robot-os".into(), fingerprint: Some(fingerprint(build)) }],
    };
    let drivers = ApprovedList::from_names("Maker", "ai-model", ["qwen3.5:9b"]);
    let mut wrong = 0;

    println!("1. The maker's list of approved software, signed by BOTH of the maker's keys.");
    let body = serde_json::to_vec(&software).expect("a list is plain data");
    let (a, b) = (sign_ed25519(&MAKER, &body), sign_ed25519(&SECOND, &body));
    let pinned = [PinnedKey::ed25519(&a.key_hex), PinnedKey::ed25519(&b.key_hex)];
    println!("   the list's own fingerprint (the value to publish): {}", software.digest_hex());
    let r = verify_all(&body, &[a.clone(), b.clone()], &pinned, &[&Ed25519]);
    wrong += !say(r.is_ok(), "the list with both signatures", "") as i32;
    let r = verify_all(&body, &[a.clone()], &pinned, &[&Ed25519]);
    wrong += say(r.is_ok(), "the list with only one signature", &r.err().map(|e| e.to_string()).unwrap_or_default()) as i32;
    let mut edited = body.clone();
    edited[20] ^= 1;
    let r = verify_all(&edited, &[a, b], &pinned, &[&Ed25519]);
    wrong += say(r.is_ok(), "the list with one letter changed", &r.err().map(|e| e.to_string()).unwrap_or_default()) as i32;

    println!("2. Someone asks the robot: what are you running, and which AI is driving?");
    let device_key = ed25519_public_hex(&DEVICE);
    let now = 1_797_000_000u64;
    let ask = |statement: Statement, nonce: &str| {
        let signed = statement.sign(&DEVICE);
        verify_statement(&signed, &Expect { device_key_hex: &device_key, nonce, now_unix: now, max_age_secs: 30, software: &software, drivers: Some(&drivers) })
    };
    let honest = |nonce: &str| Statement {
        maker: "Maker".into(),
        device: "unit-0001".into(),
        software: Item::with_fingerprint("robot-os", &fingerprint(build)),
        driver: Some(Item::named("qwen3.5:9b")),
        nonce: nonce.into(),
        issued_unix: now - 1,
    };
    let r = ask(honest("question-7"), "question-7");
    wrong += !say(r.is_ok(), "the maker's build, driven by an approved model", "") as i32;

    println!("3. Now three ways of cheating.");
    let mut custom = honest("question-8");
    custom.software = Item::with_fingerprint("robot-os", &fingerprint(b"a custom OS wearing the same name"));
    let r = ask(custom, "question-8");
    wrong += say(r.is_ok(), "a custom OS wearing the approved name", &r.err().map(|e| e.to_string()).unwrap_or_default()) as i32;
    let mut other_ai = honest("question-9");
    other_ai.driver = Some(Item::named("some-uncensored-model:latest"));
    let r = ask(other_ai, "question-9");
    wrong += say(r.is_ok(), "the right software, driven by a model nobody approved", &r.err().map(|e| e.to_string()).unwrap_or_default()) as i32;
    let r = ask(honest("question-7"), "question-10");
    wrong += say(r.is_ok(), "yesterday's honest answer played again", &r.err().map(|e| e.to_string()).unwrap_or_default()) as i32;

    if wrong == 0 {
        println!("All seven went the way they should: two accepted, five refused.");
        0
    } else {
        println!("{wrong} of the checks went the WRONG way.");
        1
    }
}
