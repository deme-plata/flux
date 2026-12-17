//! The statement: a device's signed answer to "what are you running, and which AI is driving?".

use crate::{put, put_opt, ApprovedList, Ed25519, Error, SigScheme};
use serde::{Deserialize, Serialize};

/// How far ahead of the checker's clock a statement may be dated. Clocks differ a little.
pub const CLOCK_SKEW_SECS: u64 = 60;

/// One thing the device says it runs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Item {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fingerprint: Option<String>,
}

impl Item {
    pub fn named(name: &str) -> Self {
        Item { name: name.to_string(), version: None, fingerprint: None }
    }

    pub fn with_fingerprint(name: &str, fingerprint: &str) -> Self {
        Item { name: name.to_string(), version: None, fingerprint: Some(fingerprint.to_string()) }
    }
}

/// What a device says about itself. `nonce` is the question it was just asked: the checker picks
/// a fresh random one each time, so an answer recorded yesterday is useless today.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Statement {
    pub maker: String,
    pub device: String,
    pub software: Item,
    /// The AI model in charge, when there is one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub driver: Option<Item>,
    pub nonce: String,
    pub issued_unix: u64,
}

/// A statement with the device key's signature.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SignedStatement {
    pub statement: Statement,
    pub key_hex: String,
    pub sig_hex: String,
}

/// Exactly what was stated goes under the signature, spaces and capitals included. Names are
/// compared loosely only later, against the list; the signature itself forgives nothing.
fn put_item(buf: &mut Vec<u8>, item: &Item) {
    put(buf, item.name.as_bytes());
    put_opt(buf, item.version.as_deref());
    put_opt(buf, item.fingerprint.as_deref());
}

impl Statement {
    /// The exact bytes that are signed. Every field has its length in front, so no two different
    /// statements share an encoding.
    pub fn canonical_bytes(&self) -> Vec<u8> {
        let mut buf = Vec::new();
        put(&mut buf, b"flux-guardian/statement/v1");
        put(&mut buf, self.maker.as_bytes());
        put(&mut buf, self.device.as_bytes());
        put_item(&mut buf, &self.software);
        match &self.driver {
            None => buf.push(0),
            Some(d) => {
                buf.push(1);
                put_item(&mut buf, d);
            }
        }
        put(&mut buf, self.nonce.as_bytes());
        buf.extend_from_slice(&self.issued_unix.to_le_bytes());
        buf
    }

    /// Sign with the device's Ed25519 seed.
    pub fn sign(self, device_seed: &[u8; 32]) -> SignedStatement {
        let sig = crate::sign_ed25519(device_seed, &self.canonical_bytes());
        SignedStatement { statement: self, key_hex: sig.key_hex, sig_hex: sig.sig_hex }
    }
}

/// What the checker expects.
pub struct Expect<'a> {
    /// The device key the checker already knows (from the maker's record, never from the statement).
    pub device_key_hex: &'a str,
    /// The question the checker just asked.
    pub nonce: &'a str,
    pub now_unix: u64,
    pub max_age_secs: u64,
    /// What software this maker approves.
    pub software: &'a ApprovedList,
    /// Which AI models may drive. `None` = the checker has no opinion, and the report says so.
    pub drivers: Option<&'a ApprovedList>,
}

/// What was learned about the AI in charge.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DriverReport {
    /// The device names no AI model.
    None,
    /// The model is on the checker's list. `pinned` as in [`crate::Verdict::Approved`].
    Approved { name: String, pinned: bool },
    /// The device names a model and the checker gave no list to hold it against.
    Unchecked { name: String },
}

/// A statement that passed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Report {
    pub software: String,
    /// True when the software's fingerprint matched; false when only its name was on the list.
    pub software_pinned: bool,
    pub driver: DriverReport,
}

/// Check a statement. The order is deliberate: who signed, is the signature real, is it an answer
/// to OUR question, is it fresh, and only then what it claims.
pub fn verify_statement(signed: &SignedStatement, expect: &Expect<'_>) -> Result<Report, Error> {
    let want_key = hex::decode(expect.device_key_hex.trim()).map_err(|_| Error::BadHex("the expected device key"))?;
    let got_key = hex::decode(signed.key_hex.trim()).map_err(|_| Error::BadHex("the statement's key"))?;
    if want_key != got_key {
        return Err(Error::WrongDevice);
    }
    let sig = hex::decode(signed.sig_hex.trim()).map_err(|_| Error::BadHex("the statement's signature"))?;
    let s = &signed.statement;
    if !Ed25519.verify(&want_key, &s.canonical_bytes(), &sig) {
        return Err(Error::BadSignature { scheme: "ed25519".into(), key_hex: expect.device_key_hex.trim().to_string() });
    }
    if s.nonce != expect.nonce {
        return Err(Error::WrongNonce);
    }
    if s.issued_unix > expect.now_unix.saturating_add(CLOCK_SKEW_SECS) {
        return Err(Error::FromTheFuture { ahead_secs: s.issued_unix - expect.now_unix });
    }
    let age = expect.now_unix.saturating_sub(s.issued_unix);
    if age > expect.max_age_secs {
        return Err(Error::Stale { age_secs: age, max_age_secs: expect.max_age_secs });
    }
    let software_pinned = match expect.software.check(&s.software.name, s.software.fingerprint.as_deref()) {
        crate::Verdict::Approved { pinned } => pinned,
        verdict => return Err(Error::NotApproved { what: "software", name: s.software.name.clone(), verdict }),
    };
    let driver = match (&s.driver, expect.drivers) {
        (None, _) => DriverReport::None,
        (Some(d), None) => DriverReport::Unchecked { name: d.name.clone() },
        (Some(d), Some(list)) => match list.check(&d.name, d.fingerprint.as_deref()) {
            crate::Verdict::Approved { pinned } => DriverReport::Approved { name: d.name.clone(), pinned },
            verdict => return Err(Error::NotApproved { what: "AI model", name: d.name.clone(), verdict }),
        },
    };
    Ok(Report { software: s.software.name.clone(), software_pinned, driver })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ed25519_public_hex, fingerprint, Entry, Verdict};

    const DEVICE: [u8; 32] = [11u8; 32];
    const OTHER_DEVICE: [u8; 32] = [12u8; 32];
    const NOW: u64 = 1_797_000_000;

    fn software_list() -> ApprovedList {
        ApprovedList {
            maker: "Maker".into(),
            kind: "software".into(),
            entries: vec![Entry { name: "robot-os".into(), fingerprint: Some(fingerprint(b"the maker's build")) }],
        }
    }

    fn drivers() -> ApprovedList {
        ApprovedList::from_names("Maker", "ai-model", ["qwen3.5:9b"])
    }

    fn honest(nonce: &str) -> Statement {
        Statement {
            maker: "Maker".into(),
            device: "unit-0001".into(),
            software: Item::with_fingerprint("robot-os", &fingerprint(b"the maker's build")),
            driver: Some(Item::named("qwen3.5:9b")),
            nonce: nonce.into(),
            issued_unix: NOW - 2,
        }
    }

    fn check(signed: &SignedStatement, nonce: &str, sw: &ApprovedList, dr: Option<&ApprovedList>) -> Result<Report, Error> {
        let key = ed25519_public_hex(&DEVICE);
        verify_statement(signed, &Expect { device_key_hex: &key, nonce, now_unix: NOW, max_age_secs: 30, software: sw, drivers: dr })
    }

    #[test]
    fn an_honest_answer_passes_and_says_how_sure_it_is() {
        let signed = honest("q-1").sign(&DEVICE);
        let report = check(&signed, "q-1", &software_list(), Some(&drivers())).unwrap();
        assert_eq!(report, Report {
            software: "robot-os".into(),
            software_pinned: true,
            driver: DriverReport::Approved { name: "qwen3.5:9b".into(), pinned: false },
        });
    }

    #[test]
    fn a_custom_os_under_the_approved_name_is_refused() {
        let mut s = honest("q-1");
        s.software = Item::with_fingerprint("robot-os", &fingerprint(b"a custom OS"));
        let got = check(&s.sign(&DEVICE), "q-1", &software_list(), Some(&drivers()));
        assert!(matches!(got, Err(Error::NotApproved { what: "software", verdict: Verdict::WrongFingerprint { .. }, .. })), "{got:?}");
    }

    #[test]
    fn an_ai_model_that_is_not_on_the_list_is_refused_by_name() {
        let mut s = honest("q-1");
        s.driver = Some(Item::named("some-uncensored-model:latest"));
        let got = check(&s.sign(&DEVICE), "q-1", &software_list(), Some(&drivers()));
        assert_eq!(got, Err(Error::NotApproved { what: "AI model", name: "some-uncensored-model:latest".into(), verdict: Verdict::NotListed }));
    }

    #[test]
    fn yesterdays_answer_does_not_answer_todays_question() {
        let signed = honest("q-1").sign(&DEVICE);
        assert_eq!(check(&signed, "q-2", &software_list(), Some(&drivers())), Err(Error::WrongNonce));
    }

    #[test]
    fn an_old_answer_and_an_answer_from_the_future_are_refused() {
        let mut old = honest("q-1");
        old.issued_unix = NOW - 31;
        assert_eq!(check(&old.sign(&DEVICE), "q-1", &software_list(), None), Err(Error::Stale { age_secs: 31, max_age_secs: 30 }));
        let mut edge = honest("q-1");
        edge.issued_unix = NOW - 30;
        assert!(check(&edge.sign(&DEVICE), "q-1", &software_list(), None).is_ok(), "exactly the limit still passes");
        let mut ahead = honest("q-1");
        ahead.issued_unix = NOW + CLOCK_SKEW_SECS + 1;
        assert_eq!(check(&ahead.sign(&DEVICE), "q-1", &software_list(), None), Err(Error::FromTheFuture { ahead_secs: CLOCK_SKEW_SECS + 1 }));
        let mut skew = honest("q-1");
        skew.issued_unix = NOW + CLOCK_SKEW_SECS;
        assert!(check(&skew.sign(&DEVICE), "q-1", &software_list(), None).is_ok(), "a clock one minute ahead is normal");
    }

    #[test]
    fn another_devices_answer_is_refused_even_when_it_is_well_signed() {
        let signed = honest("q-1").sign(&OTHER_DEVICE);
        assert_eq!(check(&signed, "q-1", &software_list(), Some(&drivers())), Err(Error::WrongDevice));
    }

    #[test]
    fn changing_any_field_after_signing_breaks_the_signature() {
        let signed = honest("q-1").sign(&DEVICE);
        let edits: Vec<Box<dyn Fn(&mut Statement)>> = vec![
            Box::new(|s| s.maker.push('x')),
            Box::new(|s| s.device.push('x')),
            Box::new(|s| s.software.name.push('x')),
            Box::new(|s| s.software.version = Some("2".into())),
            Box::new(|s| s.software.fingerprint = None),
            Box::new(|s| s.driver = None),
            Box::new(|s| s.driver = Some(Item::named("qwen3.5:9b "))),
            Box::new(|s| s.issued_unix += 1),
        ];
        for (i, edit) in edits.iter().enumerate() {
            let mut forged = signed.clone();
            edit(&mut forged.statement);
            let got = check(&forged, "q-1", &software_list(), Some(&drivers()));
            assert!(matches!(got, Err(Error::BadSignature { .. })), "edit {i} was not noticed: {got:?}");
        }
        let mut renonced = signed.clone();
        renonced.statement.nonce = "q-2".into();
        assert!(matches!(check(&renonced, "q-2", &software_list(), None), Err(Error::BadSignature { .. })), "the nonce is signed too");
    }

    #[test]
    fn with_no_driver_list_the_report_says_the_model_was_not_checked() {
        let signed = honest("q-1").sign(&DEVICE);
        let report = check(&signed, "q-1", &software_list(), None).unwrap();
        assert_eq!(report.driver, DriverReport::Unchecked { name: "qwen3.5:9b".into() });
        let mut quiet = honest("q-1");
        quiet.driver = None;
        assert_eq!(check(&quiet.sign(&DEVICE), "q-1", &software_list(), Some(&drivers())).unwrap().driver, DriverReport::None);
    }

    #[test]
    fn a_statement_survives_a_trip_through_json() {
        let signed = honest("q-1").sign(&DEVICE);
        let text = serde_json::to_string(&signed).unwrap();
        let back: SignedStatement = serde_json::from_str(&text).unwrap();
        assert_eq!(back, signed);
        assert!(check(&back, "q-1", &software_list(), Some(&drivers())).is_ok());
    }
}
