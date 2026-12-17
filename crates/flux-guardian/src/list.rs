//! The approved list: what may run, by name and (when the maker pins it) by fingerprint.

use crate::{norm, put, put_opt};
use serde::{Deserialize, Serialize};

/// One approved thing. With a fingerprint it approves exactly those bytes; without one it approves
/// the name, whatever bytes carry it (weaker, and [`Verdict::Approved`] says so).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fingerprint: Option<String>,
}

/// Everything one maker approves of one kind (`"software"`, `"ai-model"`, …).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApprovedList {
    pub maker: String,
    pub kind: String,
    pub entries: Vec<Entry>,
}

/// The answer to "is this on the list?".
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    /// On the list. `pinned` is true when the fingerprint matched, false when only the name did.
    Approved { pinned: bool },
    /// The name is not on the list at all.
    NotListed,
    /// The list pins this name to a fingerprint and none was shown.
    FingerprintMissing { expected: String },
    /// The list pins this name to a fingerprint and a different one was shown.
    WrongFingerprint { expected: String, got: String },
}

impl Verdict {
    pub fn is_approved(&self) -> bool {
        matches!(self, Verdict::Approved { .. })
    }
}

impl std::fmt::Display for Verdict {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Verdict::Approved { pinned: true } => write!(f, "approved, and the fingerprint matches"),
            Verdict::Approved { pinned: false } => write!(f, "approved by name (the list holds no fingerprint for it)"),
            Verdict::NotListed => write!(f, "the name is not on the list"),
            Verdict::FingerprintMissing { expected } => {
                write!(f, "the list wants the fingerprint {expected} and none was shown")
            }
            Verdict::WrongFingerprint { expected, got } => {
                write!(f, "the list wants the fingerprint {expected} and this one is {got}")
            }
        }
    }
}

impl ApprovedList {
    /// A list of names with no fingerprints. Repeated names (compared without case) are kept once.
    pub fn from_names<I, S>(maker: &str, kind: &str, names: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        let mut entries: Vec<Entry> = Vec::new();
        for n in names {
            let name = n.as_ref().trim();
            if name.is_empty() || entries.iter().any(|e| norm(&e.name) == norm(name)) {
                continue;
            }
            entries.push(Entry { name: name.to_string(), fingerprint: None });
        }
        ApprovedList { maker: maker.to_string(), kind: kind.to_string(), entries }
    }

    /// Is `name` approved? Pass the fingerprint of the actual bytes when you have it.
    ///
    /// A name may appear more than once (two approved versions). Any entry whose fingerprint
    /// matches approves it for certain. An entry without a fingerprint approves the name alone.
    /// Otherwise the name is known and these are not the approved bytes.
    pub fn check(&self, name: &str, fingerprint: Option<&str>) -> Verdict {
        let want = norm(name);
        let got = fingerprint.map(norm);
        let mut seen = false;
        let mut name_only = false;
        let mut expected: Option<String> = None;
        for e in self.entries.iter().filter(|e| norm(&e.name) == want) {
            seen = true;
            match &e.fingerprint {
                None => name_only = true,
                Some(fp) => {
                    if got.as_deref() == Some(norm(fp).as_str()) {
                        return Verdict::Approved { pinned: true };
                    }
                    expected.get_or_insert_with(|| fp.clone());
                }
            }
        }
        if !seen {
            return Verdict::NotListed;
        }
        if name_only {
            return Verdict::Approved { pinned: false };
        }
        let expected = expected.unwrap_or_default();
        match fingerprint {
            None => Verdict::FingerprintMissing { expected },
            Some(g) => Verdict::WrongFingerprint { expected, got: g.trim().to_string() },
        }
    }

    /// The bytes the list's own fingerprint is taken over. Entries are sorted first, because a
    /// list is a set: the same approvals in another order are the same list.
    pub fn canonical_bytes(&self) -> Vec<u8> {
        let mut rows: Vec<(String, Option<String>)> =
            self.entries.iter().map(|e| (norm(&e.name), e.fingerprint.as_deref().map(norm))).collect();
        rows.sort();
        rows.dedup();
        let mut buf = Vec::new();
        put(&mut buf, b"flux-guardian/list/v1");
        put(&mut buf, self.maker.trim().as_bytes());
        put(&mut buf, norm(&self.kind).as_bytes());
        buf.extend_from_slice(&(rows.len() as u64).to_le_bytes());
        for (name, fp) in &rows {
            put(&mut buf, name.as_bytes());
            put_opt(&mut buf, fp.as_deref());
        }
        buf
    }

    /// One fingerprint for the whole list: the value to publish where nobody can quietly change it.
    pub fn digest_hex(&self) -> String {
        blake3::hash(&self.canonical_bytes()).to_hex().to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pinned(name: &str, fp: &str) -> Entry {
        Entry { name: name.into(), fingerprint: Some(fp.into()) }
    }

    #[test]
    fn a_name_on_the_list_is_approved_by_name_and_a_stranger_is_not() {
        let l = ApprovedList::from_names("SIGIL", "ai-model", ["qwen3:8b", "qwen3:4b"]);
        assert_eq!(l.check("qwen3:8b", None), Verdict::Approved { pinned: false });
        assert_eq!(l.check(" QWEN3:8B ", None), Verdict::Approved { pinned: false }, "case and spaces do not make a new name");
        assert_eq!(l.check("qwythos-9b:flux", None), Verdict::NotListed);
        assert_eq!(l.check("qwen3:8", None), Verdict::NotListed, "a shorter name is another name");
        assert_eq!(l.check("", None), Verdict::NotListed);
    }

    #[test]
    fn a_pinned_name_needs_the_right_bytes() {
        let good = crate::fingerprint(b"the real program");
        let l = ApprovedList { maker: "M".into(), kind: "software".into(), entries: vec![pinned("robot-os", &good)] };
        assert_eq!(l.check("robot-os", Some(&good)), Verdict::Approved { pinned: true });
        assert_eq!(l.check("robot-os", Some(&good.to_uppercase())), Verdict::Approved { pinned: true });
        let other = crate::fingerprint(b"a custom OS under the same name");
        assert_eq!(l.check("robot-os", Some(&other)), Verdict::WrongFingerprint { expected: good.clone(), got: other });
        assert_eq!(l.check("robot-os", None), Verdict::FingerprintMissing { expected: good });
    }

    #[test]
    fn two_approved_versions_of_one_name_both_pass_and_a_third_does_not() {
        let (v1, v2, v3) = (crate::fingerprint(b"v1"), crate::fingerprint(b"v2"), crate::fingerprint(b"v3"));
        let l = ApprovedList { maker: "M".into(), kind: "software".into(), entries: vec![pinned("os", &v1), pinned("os", &v2)] };
        assert!(l.check("os", Some(&v1)).is_approved() && l.check("os", Some(&v2)).is_approved());
        assert!(!l.check("os", Some(&v3)).is_approved());
    }

    #[test]
    fn a_name_only_entry_beside_a_pinned_one_says_which_kind_of_approval_it_was() {
        let good = crate::fingerprint(b"pinned bytes");
        let l = ApprovedList {
            maker: "M".into(),
            kind: "software".into(),
            entries: vec![pinned("os", &good), Entry { name: "os".into(), fingerprint: None }],
        };
        assert_eq!(l.check("os", Some(&good)), Verdict::Approved { pinned: true });
        assert_eq!(l.check("os", Some(&crate::fingerprint(b"other"))), Verdict::Approved { pinned: false });
    }

    #[test]
    fn the_digest_ignores_order_and_case_and_notices_every_real_change() {
        let a = ApprovedList::from_names("SIGIL", "ai-model", ["qwen3:8b", "qwen3:4b", "qwen3:1.7b"]);
        let b = ApprovedList::from_names("SIGIL", "AI-Model", ["QWEN3:1.7b", "qwen3:8b", "qwen3:4b", "qwen3:8b"]);
        assert_eq!(a.digest_hex(), b.digest_hex());
        let more = ApprovedList::from_names("SIGIL", "ai-model", ["qwen3:8b", "qwen3:4b", "qwen3:1.7b", "qwythos-9b:flux"]);
        assert_ne!(a.digest_hex(), more.digest_hex(), "one more model is another list");
        let other_maker = ApprovedList::from_names("Someone", "ai-model", ["qwen3:8b", "qwen3:4b", "qwen3:1.7b"]);
        assert_ne!(a.digest_hex(), other_maker.digest_hex());
        let mut pinned_list = a.clone();
        pinned_list.entries[0].fingerprint = Some(crate::fingerprint(b"x"));
        assert_ne!(a.digest_hex(), pinned_list.digest_hex(), "pinning a name changes the list");
    }

    #[test]
    fn a_list_survives_a_trip_through_json() {
        let l = ApprovedList {
            maker: "M".into(),
            kind: "software".into(),
            entries: vec![pinned("os", &crate::fingerprint(b"x")), Entry { name: "tool".into(), fingerprint: None }],
        };
        let text = serde_json::to_string(&l).unwrap();
        assert!(!text.contains("null"), "a missing fingerprint is left out, not written as null: {text}");
        assert_eq!(serde_json::from_str::<ApprovedList>(&text).unwrap(), l);
    }
}
