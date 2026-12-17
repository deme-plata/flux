//! flux-guardian — run only what its maker signed, and say what you are running.
//!
//! The picture: in the old West every honest steer wore its owner's brand, and the brand book
//! hung where anyone could read it. This crate is the brand and the brand book for software.
//! It gives a device (a node, a phone app, one day a robot) three abilities:
//!
//! 1. **An approved list** ([`ApprovedList`]): the names, and when the maker pins them the exact
//!    fingerprints, of what may run. A list has one fingerprint of its own ([`ApprovedList::digest`]),
//!    so it can be published where nobody can quietly change it.
//! 2. **A signed list** ([`verify_all`]): the list counts only when EVERY key the device was built
//!    to trust has signed its exact bytes. One trusted key gives today's SIGIL rule; two give
//!    "both must sign". A signature from any other key never counts.
//! 3. **A statement** ([`Statement`]): the device's signed answer to "what are you running, and
//!    which AI is driving?", bound to a question asked just now so an old answer cannot be replayed,
//!    and checked against the approved lists ([`verify_statement`]).
//!
//! The rule this crate is written by: **privacy for people, accountability for machines.**
//! It checks and it proves. It never steers a machine, never moves money, never talks to a
//! network and never hides who made something.
//!
//! # What it cannot do (said plainly)
//!
//! * **Software alone cannot prove it was not replaced.** Whoever swaps the whole program swaps
//!   this check too. A real device needs a chip that makes the very first check before any
//!   software runs; that part belongs to whoever builds the device. This crate is the software
//!   half and the public-record half.
//! * **A name is weaker than a fingerprint.** An entry without a fingerprint approves a NAME, and
//!   a different file can carry the same name. [`Verdict::Approved`] says which kind it was.
//! * **Only Ed25519 is built in.** Other signature kinds plug in through [`SigScheme`]; none is
//!   included yet.

#![forbid(unsafe_code)]

mod list;
mod signed;
mod statement;

pub use list::{ApprovedList, Entry, Verdict};
pub use signed::{ed25519_public_hex, sign_ed25519, verify_all, verify_ed25519, Ed25519, PinnedKey, SigScheme, Signature};
pub use statement::{verify_statement, DriverReport, Expect, Item, Report, SignedStatement, Statement, CLOCK_SKEW_SECS};

/// Why something was refused. Every variant reads as a plain sentence through `Display`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// The caller trusts no key at all; a check that trusts nobody must not pass.
    NothingPinned,
    /// A trusted key names a signature kind this build cannot check.
    UnknownScheme(String),
    /// A trusted key has not signed.
    MissingSignature { scheme: String, key_hex: String },
    /// A trusted key's signature is there and does not fit these bytes.
    BadSignature { scheme: String, key_hex: String },
    /// A key or signature is not valid hex of the right length.
    BadHex(&'static str),
    /// The statement was signed by a different device key than the one expected.
    WrongDevice,
    /// The statement answers a different question (an old answer played again).
    WrongNonce,
    /// The statement is older than the caller accepts.
    Stale { age_secs: u64, max_age_secs: u64 },
    /// The statement is dated later than now, by more than clocks normally differ.
    FromTheFuture { ahead_secs: u64 },
    /// What the device says it runs is not on the approved list.
    NotApproved { what: &'static str, name: String, verdict: Verdict },
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::NothingPinned => write!(f, "no trusted key was given, so nothing can be accepted"),
            Error::UnknownScheme(s) => write!(f, "this build cannot check `{s}` signatures"),
            Error::MissingSignature { scheme, key_hex } => {
                write!(f, "the trusted {scheme} key {} has not signed this", short(key_hex))
            }
            Error::BadSignature { scheme, key_hex } => {
                write!(f, "the signature from the trusted {scheme} key {} does not fit these bytes", short(key_hex))
            }
            Error::BadHex(what) => write!(f, "{what} is not valid hex of the right length"),
            Error::WrongDevice => write!(f, "the statement was signed by a different device than the one expected"),
            Error::WrongNonce => write!(f, "the statement answers a different question (an old answer played again)"),
            Error::Stale { age_secs, max_age_secs } => {
                write!(f, "the statement is {age_secs} s old and at most {max_age_secs} s is accepted")
            }
            Error::FromTheFuture { ahead_secs } => write!(f, "the statement is dated {ahead_secs} s in the future"),
            Error::NotApproved { what, name, verdict } => write!(f, "the {what} `{name}` is not approved: {verdict}"),
        }
    }
}

impl std::error::Error for Error {}

/// The first twelve characters of a key, for messages (a whole key is noise to a reader).
fn short(key_hex: &str) -> String {
    let k = key_hex.trim();
    if k.chars().count() > 12 { format!("{}…", k.chars().take(12).collect::<String>()) } else { k.to_string() }
}

/// The fingerprint of some bytes: `b3:` followed by their BLAKE3 hash in hex.
pub fn fingerprint(bytes: &[u8]) -> String {
    format!("b3:{}", blake3::hash(bytes).to_hex())
}

/// The fingerprint of a file, read in pieces so a large file does not have to fit in memory.
pub fn fingerprint_file(path: &std::path::Path) -> std::io::Result<String> {
    use std::io::Read;
    let mut file = std::fs::File::open(path)?;
    let mut hasher = blake3::Hasher::new();
    let mut buf = vec![0u8; 1 << 16];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(format!("b3:{}", hasher.finalize().to_hex()))
}

/// One field of a canonical encoding: its length as eight little-endian bytes, then the bytes.
/// With a length in front, `("ab","c")` and `("a","bc")` can never encode to the same bytes.
pub(crate) fn put(buf: &mut Vec<u8>, field: &[u8]) {
    buf.extend_from_slice(&(field.len() as u64).to_le_bytes());
    buf.extend_from_slice(field);
}

/// An optional field: one byte saying whether it is there, then the field.
pub(crate) fn put_opt(buf: &mut Vec<u8>, field: Option<&str>) {
    match field {
        None => buf.push(0),
        Some(s) => {
            buf.push(1);
            put(buf, s.as_bytes());
        }
    }
}

/// Names and fingerprints are compared without regard to case or surrounding spaces.
pub(crate) fn norm(s: &str) -> String {
    s.trim().to_ascii_lowercase()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_fingerprint_names_the_bytes_and_nothing_else() {
        assert_eq!(fingerprint(b"abc"), fingerprint(b"abc"));
        assert_ne!(fingerprint(b"abc"), fingerprint(b"abd"));
        assert!(fingerprint(b"").starts_with("b3:") && fingerprint(b"").len() == 3 + 64);
    }

    #[test]
    fn a_file_and_its_bytes_have_the_same_fingerprint() {
        let dir = std::env::temp_dir().join(format!("flux-guardian-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("big.bin");
        // larger than the 64 KiB read buffer, so the loop runs more than once
        let bytes: Vec<u8> = (0..200_000u32).map(|i| (i % 251) as u8).collect();
        std::fs::write(&path, &bytes).unwrap();
        assert_eq!(fingerprint_file(&path).unwrap(), fingerprint(&bytes));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn field_lengths_keep_neighbours_apart() {
        let (mut a, mut b) = (Vec::new(), Vec::new());
        put(&mut a, b"ab");
        put(&mut a, b"c");
        put(&mut b, b"a");
        put(&mut b, b"bc");
        assert_ne!(a, b);
    }

    #[test]
    fn a_missing_field_is_not_an_empty_field() {
        let (mut a, mut b) = (Vec::new(), Vec::new());
        put_opt(&mut a, None);
        put_opt(&mut b, Some(""));
        assert_ne!(a, b);
    }

    #[test]
    fn every_refusal_reads_as_a_sentence() {
        let e = Error::MissingSignature { scheme: "ed25519".into(), key_hex: "a78061cfb9e2b2cdd5e876da".into() };
        assert_eq!(e.to_string(), "the trusted ed25519 key a78061cfb9e2… has not signed this");
        assert!(Error::NothingPinned.to_string().contains("nothing can be accepted"));
    }
}
