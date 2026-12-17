//! Signed bytes: a file counts only when every key the device trusts has signed it.

use crate::{norm, Error};
use serde::{Deserialize, Serialize};

/// A kind of signature this crate can check. Ed25519 is built in; others plug in from outside.
pub trait SigScheme {
    /// The name used in [`PinnedKey::scheme`] and [`Signature::scheme`], lower case.
    fn id(&self) -> &'static str;
    /// Is `sig` a valid signature of `msg` under `key`? Malformed input is simply `false`.
    fn verify(&self, key: &[u8], msg: &[u8], sig: &[u8]) -> bool;
}

/// Ed25519, checked strictly (weak keys and non-standard signatures are refused).
pub struct Ed25519;

impl SigScheme for Ed25519 {
    fn id(&self) -> &'static str {
        "ed25519"
    }

    fn verify(&self, key: &[u8], msg: &[u8], sig: &[u8]) -> bool {
        let Ok(key) = <[u8; 32]>::try_from(key) else { return false };
        let Ok(sig) = <[u8; 64]>::try_from(sig) else { return false };
        let Ok(vk) = ed25519_dalek::VerifyingKey::from_bytes(&key) else { return false };
        vk.verify_strict(msg, &ed25519_dalek::Signature::from_bytes(&sig)).is_ok()
    }
}

/// A key the device was built to trust. It lives in the program, never in the file being checked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PinnedKey {
    pub scheme: String,
    pub key_hex: String,
}

impl PinnedKey {
    pub fn ed25519(key_hex: &str) -> Self {
        PinnedKey { scheme: "ed25519".into(), key_hex: key_hex.trim().to_string() }
    }
}

/// A signature that travels with a file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Signature {
    pub scheme: String,
    pub key_hex: String,
    pub sig_hex: String,
}

/// Accept `body` only when EVERY pinned key has a valid signature over exactly these bytes.
///
/// Signatures from keys that are not pinned are ignored: they can neither help nor harm. An
/// empty pinned list is refused, because a check that trusts nobody would otherwise pass.
pub fn verify_all(body: &[u8], sigs: &[Signature], pinned: &[PinnedKey], schemes: &[&dyn SigScheme]) -> Result<(), Error> {
    if pinned.is_empty() {
        return Err(Error::NothingPinned);
    }
    for want in pinned {
        let scheme_id = norm(&want.scheme);
        let Some(scheme) = schemes.iter().find(|s| s.id() == scheme_id) else {
            return Err(Error::UnknownScheme(want.scheme.clone()));
        };
        let key = hex::decode(want.key_hex.trim()).map_err(|_| Error::BadHex("a trusted key"))?;
        let mut offered = false;
        let mut ok = false;
        for s in sigs.iter().filter(|s| norm(&s.scheme) == scheme_id && norm(&s.key_hex) == norm(&want.key_hex)) {
            offered = true;
            if let Ok(sig) = hex::decode(s.sig_hex.trim()) {
                if scheme.verify(&key, body, &sig) {
                    ok = true;
                    break;
                }
            }
        }
        if !ok {
            let (scheme, key_hex) = (want.scheme.clone(), want.key_hex.clone());
            return Err(if offered { Error::BadSignature { scheme, key_hex } } else { Error::MissingSignature { scheme, key_hex } });
        }
    }
    Ok(())
}

/// The one-key case: is `sig_hex` the Ed25519 signature of `body` under `key_hex`?
pub fn verify_ed25519(body: &[u8], sig_hex: &str, key_hex: &str) -> Result<(), Error> {
    let sig = Signature { scheme: "ed25519".into(), key_hex: key_hex.trim().to_string(), sig_hex: sig_hex.trim().to_string() };
    verify_all(body, &[sig], &[PinnedKey::ed25519(key_hex)], &[&Ed25519])
}

/// Sign `body` with an Ed25519 seed. For makers and for tests; a device that only checks never needs it.
pub fn sign_ed25519(seed: &[u8; 32], body: &[u8]) -> Signature {
    use ed25519_dalek::Signer;
    let sk = ed25519_dalek::SigningKey::from_bytes(seed);
    Signature {
        scheme: "ed25519".into(),
        key_hex: hex::encode(sk.verifying_key().to_bytes()),
        sig_hex: hex::encode(sk.sign(body).to_bytes()),
    }
}

/// The public key that belongs to an Ed25519 seed, in hex.
pub fn ed25519_public_hex(seed: &[u8; 32]) -> String {
    hex::encode(ed25519_dalek::SigningKey::from_bytes(seed).verifying_key().to_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    const MAKER: [u8; 32] = [7u8; 32];
    const SECOND: [u8; 32] = [9u8; 32];
    const STRANGER: [u8; 32] = [3u8; 32];
    const BODY: &[u8] = b"{\"approved\":[\"qwen3:8b\"]}";

    #[test]
    fn the_makers_signature_is_accepted() {
        let s = sign_ed25519(&MAKER, BODY);
        assert_eq!(verify_ed25519(BODY, &s.sig_hex, &s.key_hex), Ok(()));
        assert_eq!(verify_ed25519(BODY, &format!("{}\n", s.sig_hex), &s.key_hex.to_uppercase()), Ok(()), "a newline or capitals are not a new signature");
    }

    #[test]
    fn one_changed_byte_is_refused() {
        let s = sign_ed25519(&MAKER, BODY);
        let mut tampered = BODY.to_vec();
        tampered[14] ^= 1;
        assert!(matches!(verify_ed25519(&tampered, &s.sig_hex, &s.key_hex), Err(Error::BadSignature { .. })));
    }

    #[test]
    fn a_strangers_signature_never_counts() {
        let stranger = sign_ed25519(&STRANGER, BODY);
        let maker_key = ed25519_public_hex(&MAKER);
        // the stranger signed the right bytes with their own key: the maker's key is still missing
        let got = verify_all(BODY, &[stranger.clone()], &[PinnedKey::ed25519(&maker_key)], &[&Ed25519]);
        assert!(matches!(got, Err(Error::MissingSignature { .. })), "{got:?}");
        // the stranger's signature offered under the maker's name does not fit
        let forged = Signature { key_hex: maker_key.clone(), ..stranger };
        let got = verify_all(BODY, &[forged], &[PinnedKey::ed25519(&maker_key)], &[&Ed25519]);
        assert!(matches!(got, Err(Error::BadSignature { .. })), "{got:?}");
    }

    #[test]
    fn with_two_trusted_keys_both_must_sign() {
        let (a, b) = (sign_ed25519(&MAKER, BODY), sign_ed25519(&SECOND, BODY));
        let pinned = [PinnedKey::ed25519(&a.key_hex), PinnedKey::ed25519(&b.key_hex)];
        assert_eq!(verify_all(BODY, &[a.clone(), b.clone()], &pinned, &[&Ed25519]), Ok(()));
        assert_eq!(verify_all(BODY, &[b.clone(), a.clone()], &pinned, &[&Ed25519]), Ok(()), "the order they arrive in does not matter");
        let only_first = verify_all(BODY, &[a.clone()], &pinned, &[&Ed25519]);
        assert_eq!(only_first, Err(Error::MissingSignature { scheme: "ed25519".into(), key_hex: b.key_hex.clone() }));
        let first_twice = verify_all(BODY, &[a.clone(), a], &pinned, &[&Ed25519]);
        assert!(matches!(first_twice, Err(Error::MissingSignature { .. })), "one key signing twice is not two keys");
    }

    #[test]
    fn trusting_nobody_accepts_nothing() {
        let s = sign_ed25519(&MAKER, BODY);
        assert_eq!(verify_all(BODY, &[s], &[], &[&Ed25519]), Err(Error::NothingPinned));
    }

    #[test]
    fn a_signature_kind_this_build_cannot_check_is_refused_not_skipped() {
        let s = sign_ed25519(&MAKER, BODY);
        let pinned = [PinnedKey::ed25519(&s.key_hex), PinnedKey { scheme: "sqisign".into(), key_hex: "00".into() }];
        assert_eq!(verify_all(BODY, &[s], &pinned, &[&Ed25519]), Err(Error::UnknownScheme("sqisign".into())));
    }

    #[test]
    fn junk_is_refused_without_a_crash() {
        let key = ed25519_public_hex(&MAKER);
        assert!(verify_ed25519(BODY, "", &key).is_err());
        assert!(verify_ed25519(BODY, "zz", &key).is_err());
        assert!(verify_ed25519(BODY, &"ab".repeat(63), &key).is_err(), "63 bytes is not a signature");
        assert_eq!(verify_ed25519(BODY, &"ab".repeat(64), "not hex"), Err(Error::BadHex("a trusted key")));
        assert!(verify_ed25519(BODY, &"ab".repeat(64), "abcd").is_err(), "a two-byte key is not a key");
    }

    /// A second kind plugs in from outside, and the "both must sign" rule covers it too.
    #[test]
    fn another_signature_kind_plugs_in() {
        struct Toy;
        impl SigScheme for Toy {
            fn id(&self) -> &'static str { "toy" }
            fn verify(&self, key: &[u8], msg: &[u8], sig: &[u8]) -> bool {
                sig == blake3::keyed_hash(&<[u8; 32]>::try_from(key).unwrap_or([0; 32]), msg).as_bytes()
            }
        }
        let toy_key = [5u8; 32];
        let toy_sig = Signature {
            scheme: "toy".into(),
            key_hex: hex::encode(toy_key),
            sig_hex: hex::encode(blake3::keyed_hash(&toy_key, BODY).as_bytes()),
        };
        let ed = sign_ed25519(&MAKER, BODY);
        let pinned = [PinnedKey::ed25519(&ed.key_hex), PinnedKey { scheme: "toy".into(), key_hex: hex::encode(toy_key) }];
        assert_eq!(verify_all(BODY, &[ed.clone(), toy_sig], &pinned, &[&Ed25519, &Toy]), Ok(()));
        assert!(matches!(verify_all(BODY, &[ed], &pinned, &[&Ed25519, &Toy]), Err(Error::MissingSignature { .. })));
    }
}
