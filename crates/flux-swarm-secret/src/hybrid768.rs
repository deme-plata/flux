//! PQ-hybrid PAYMENT ENVELOPE: **X25519 + ML-KEM-768** (FIPS 203, pure-Rust RustCrypto
//! `ml-kem`, pinned `=0.3.4`) — suite [`SUITE_HYBRID768`].
//!
//! ## Why this suite exists (2026-12-04)
//! A SIGIL private payment carries a sealed envelope that tells the recipient a payment arrived
//! (value, blinding, 512-byte memo). Sealed with X25519 alone ([`crate::SUITE_X25519`]), every
//! envelope stored on chain today could be READ by a future quantum computer ("harvest now,
//! decrypt later"). This suite adds an ML-KEM-768 shared secret, so reading an envelope needs
//! BOTH X25519 and ML-KEM-768 broken.
//!
//! Three things made the older [`crate::hybrid`] (ML-KEM-1024 via C/PQClean) unusable here:
//! 1. **Size.** A 1024 ciphertext is 1,568 bytes; as hex in the JSON envelope a v7 note comes to
//!    ~4.45 KB, over SIGIL's 4,096-byte door limit. ML-KEM-768's 1,088-byte ciphertext gives
//!    3,495 bytes (exact; pinned by a test below).
//! 2. **Browser.** PQClean is C and does not build for `wasm32-unknown-unknown`; `ml-kem` is
//!    pure Rust and does, so the web wallet can seal in the page.
//! 3. **Restore.** Random keygen means a wallet restored from its words could never read its
//!    envelopes again. Here every key is derived from a 32-byte seed (see [`HybridIdentity768`]).
//!
//! ## The construction
//! ```text
//! identity (from a 32-byte seed):
//!   x_sk          = BLAKE3.derive_key(ID_X25519_CTX,  seed)          (X25519 clamps it)
//!   (d, z)        = BLAKE3.derive_key(ID_MLKEM_D_CTX, seed), BLAKE3.derive_key(ID_MLKEM_Z_CTX, seed)
//!   (dk, ek)      = ML-KEM-768.KeyGen_internal(d, z)                 (FIPS 203 §6.1, seed form)
//!
//! sender:
//!   eph           = fresh X25519 keypair (per envelope → forward secrecy for the X25519 leg)
//!   ss_x          = X25519(eph_sk, recipient_x_pk)
//!   (ct_m, ss_m)  = ML-KEM-768.Encaps(ek; m = 32 fresh OS-RNG bytes)
//!   T             = ss_x ‖ ss_m ‖ eph_pk ‖ recipient_x_pk ‖ BLAKE3(ek) ‖ ct_m   (fixed lengths)
//!   key, nonce    = BLAKE3.derive_key(KDF_CTX, T), BLAKE3.derive_key(NONCE_CTX, T)[..12]
//!   ct            = ChaCha20Poly1305(key, nonce, plaintext, aad = SUITE_HYBRID768)
//! ```
//! An X-Wing-style combiner, deliberately more conservative than X-Wing itself: X-Wing binds
//! only the X25519 transcript and relies on ML-KEM's ciphertext-binding; here `ct_m` and the
//! hash of the recipient's `ek` are ALSO in the KDF input, so swapping either component changes
//! the key. Concatenation (not XOR) keeps "break both to read".
//!
//! ## View tags — two rules, and what each one leaks to a quantum attacker
//! * [`ViewTagRule::X25519`] (default): the tag is EXACTLY today's tag
//!   ([`crate::view_tag`] over the X25519 secret only). A wallet keeps its 33-byte scan
//!   (`eph_pk ‖ vt`): one X25519 + one BLAKE3 per note, and SIGIL's existing `may_be_ours`
//!   works unchanged. **Cost, stated plainly:** an attacker who can break X25519 (a quantum
//!   computer) recovers a recipient's X25519 secret from the published key and can then compute
//!   the tag of every envelope — so it can LINK envelopes to that recipient (every true one
//!   matches, plus ~1 in 256 of all others by chance). It still cannot READ any of them: the
//!   AEAD key also needs `ss_m`. A test below demonstrates exactly this split.
//! * [`ViewTagRule::Hybrid`]: the tag is derived from the full transcript `T` (both secrets), so a
//!   quantum attacker who has only X25519 gets a uniform byte. The price: a scanner needs
//!   `eph_pk ‖ ct_m ‖ vtq` = 1,121 bytes per note instead of 33, and one ML-KEM-768 decapsulation
//!   per note. Carry it in a DIFFERENT JSON field (`"vtq"`, [`VIEW_TAG_PQ_FIELD`]) so that no
//!   scanner ever applies the wrong rule; SIGIL's g3 door today only accepts `"vt"`, so this
//!   rule needs a door change before it can be used.
//!
//! ## Compatibility
//! The envelope is the same [`SealedEnvelope`] JSON (`v`, `suite`, `eph_pk`, `ct`, `kem_ct`),
//! with the view tag appended by the caller exactly as SIGIL's `seal_tagged` does
//! ([`to_tagged_json`] reproduces it byte for byte). Old envelopes keep opening through
//! [`crate::open`] with [`HybridIdentity768::x25519`]. A reader WITHOUT this module sees a
//! hybrid envelope as `SecretError::Suite` → "not for us": the payment is invisible to it, so a
//! sender must use this suite only for recipients that published an ML-KEM key (which is how a
//! wallet says "I can read these").

use crate::{parse_pubkey_hex, view_tag_from, PublicKey, SealedEnvelope, SecretError, SecretIdentity};
use chacha20poly1305::{
    aead::{Aead, KeyInit, Payload},
    ChaCha20Poly1305, Key, Nonce,
};
use ml_kem::array::Array;
use ml_kem::{Decapsulate, DecapsulationKey768, EncapsulationKey768, KeyExport, Seed, B32};
use rand::{rngs::OsRng, RngCore};
use x25519_dalek::StaticSecret;
use zeroize::Zeroize;

/// Wire identifier (and AEAD associated data) of this suite.
pub const SUITE_HYBRID768: &str = "x25519+mlkem768-chacha20poly1305-blake3";

/// ML-KEM-768 encapsulation (public) key length, bytes (FIPS 203 Table 3).
pub const MLKEM768_EK_LEN: usize = 1184;
/// ML-KEM-768 ciphertext length, bytes (FIPS 203 Table 3).
pub const MLKEM768_CT_LEN: usize = 1088;

/// JSON field of a [`ViewTagRule::X25519`] tag — the same `"vt"` every SIGIL envelope carries.
pub const VIEW_TAG_FIELD: &str = "vt";
/// JSON field of a [`ViewTagRule::Hybrid`] tag. A different name ON PURPOSE: a scanner that only
/// knows the X25519 rule must never compare against a hybrid-rule tag (it would miss payments).
pub const VIEW_TAG_PQ_FIELD: &str = "vtq";

const ID_X25519_CTX: &str = "flux-swarm-secret v1 hybrid768 identity x25519-secret";
const ID_MLKEM_D_CTX: &str = "flux-swarm-secret v1 hybrid768 identity mlkem768-d";
const ID_MLKEM_Z_CTX: &str = "flux-swarm-secret v1 hybrid768 identity mlkem768-z";
const KDF_CTX: &str = "flux-swarm-secret v1 hybrid x25519+mlkem768 aead-key";
const NONCE_CTX: &str = "flux-swarm-secret v1 hybrid x25519+mlkem768 aead-nonce";
const VIEW_TAG_PQ_CTX: &str = "flux-swarm-secret v1 hybrid x25519+mlkem768 view-tag-pq";

/// Which secret the one-byte view tag is derived from. See the module docs for the trade-off.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ViewTagRule {
    /// Today's tag, X25519 secret only: 33-byte scan, linkable (not readable) by a quantum attacker.
    X25519,
    /// Tag over both secrets: 1,121-byte scan + one ML-KEM decapsulation per note, unlinkable.
    Hybrid,
}

impl ViewTagRule {
    /// The JSON field this rule's tag travels in.
    pub fn field(self) -> &'static str {
        match self {
            ViewTagRule::X25519 => VIEW_TAG_FIELD,
            ViewTagRule::Hybrid => VIEW_TAG_PQ_FIELD,
        }
    }
}

fn mlkem_seed_from(seed: &[u8; 32]) -> Seed {
    let mut d = blake3::derive_key(ID_MLKEM_D_CTX, seed);
    let mut z = blake3::derive_key(ID_MLKEM_Z_CTX, seed);
    let mut s = [0u8; 64];
    s[..32].copy_from_slice(&d);
    s[32..].copy_from_slice(&z);
    d.zeroize();
    z.zeroize();
    let out = Seed::from(s);
    s.zeroize();
    out
}

fn x25519_secret_from(seed: &[u8; 32]) -> [u8; 32] {
    blake3::derive_key(ID_X25519_CTX, seed)
}

/// A recipient's hybrid identity: an X25519 delivery key + an ML-KEM-768 decapsulation key.
pub struct HybridIdentity768 {
    x: SecretIdentity,
    dk: DecapsulationKey768,
    ek_bytes: Vec<u8>,
    ek_hash: [u8; 32],
}

impl HybridIdentity768 {
    /// Derive BOTH keys from one 32-byte seed. Same seed → same keys, on every client, forever
    /// (pinned by a golden-vector test). A wallet restored from its words reads its envelopes.
    pub fn from_seed(seed: &[u8; 32]) -> Self {
        let mut x_sk = x25519_secret_from(seed);
        let id = Self::from_x25519_and_seed(x_sk, seed);
        x_sk.zeroize();
        id
    }

    /// Keep an EXISTING X25519 delivery key (e.g. the `pk_enc` a SIGIL wallet already publishes)
    /// and derive only the ML-KEM-768 key from `mlkem_seed`. Then the wallet's one X25519 key
    /// finds old (X25519-only) and new (hybrid) payments in the same 33-byte scan, and its
    /// published key grows only by the 1,184-byte ML-KEM key. The two suites stay domain-separated
    /// (different suite string, different KDF contexts), so sharing the X25519 key between them
    /// cannot make one suite's envelope open as the other's.
    pub fn from_x25519_and_seed(x_sk: [u8; 32], mlkem_seed: &[u8; 32]) -> Self {
        let x = SecretIdentity::from_sk_bytes(x_sk);
        let dk = DecapsulationKey768::from_seed(mlkem_seed_from(mlkem_seed));
        let ek_bytes = dk.encapsulation_key().to_bytes().to_vec();
        debug_assert_eq!(ek_bytes.len(), MLKEM768_EK_LEN);
        let ek_hash = *blake3::hash(&ek_bytes).as_bytes();
        Self { x, dk, ek_bytes, ek_hash }
    }

    /// A fresh random identity (tests, throwaway keys). Real wallets use [`Self::from_seed`].
    pub fn generate() -> Self {
        let mut seed = [0u8; 32];
        OsRng.fill_bytes(&mut seed);
        let id = Self::from_seed(&seed);
        seed.zeroize();
        id
    }

    /// The publishable hybrid key: what a sender needs to seal to this identity.
    pub fn public(&self) -> HybridPublicKey768 {
        HybridPublicKey768 {
            x: self.x.public_key(),
            ek: self.dk.encapsulation_key().clone(),
            ek_bytes: self.ek_bytes.clone(),
            ek_hash: self.ek_hash,
        }
    }

    /// The X25519 half — opens OLD (X25519-only) envelopes through [`crate::open`] and computes
    /// [`ViewTagRule::X25519`] tags through [`crate::view_tag`].
    pub fn x25519(&self) -> &SecretIdentity {
        &self.x
    }
}

/// A recipient's hybrid public key: X25519 public key + validated ML-KEM-768 encapsulation key.
#[derive(Clone)]
pub struct HybridPublicKey768 {
    /// X25519 delivery key (32 bytes).
    pub x: PublicKey,
    ek: EncapsulationKey768,
    ek_bytes: Vec<u8>,
    ek_hash: [u8; 32],
}

impl std::fmt::Debug for HybridPublicKey768 {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HybridPublicKey768")
            .field("x", &hex::encode(self.x.to_bytes()))
            .field("ek_blake3", &hex::encode(self.ek_hash))
            .finish()
    }
}

impl HybridPublicKey768 {
    /// Build from the two published parts. The ML-KEM key is checked as FIPS 203 §7.2 requires
    /// (exact length, every coefficient < q); a malformed key is [`SecretError::Malformed`].
    pub fn from_parts(x_pk: [u8; 32], mlkem_ek: &[u8]) -> Result<Self, SecretError> {
        let arr = Array::try_from(mlkem_ek).map_err(|_| SecretError::Malformed)?;
        let ek = EncapsulationKey768::new(&arr).map_err(|_| SecretError::Malformed)?;
        Ok(Self {
            x: PublicKey::from(x_pk),
            ek,
            ek_bytes: mlkem_ek.to_vec(),
            ek_hash: *blake3::hash(mlkem_ek).as_bytes(),
        })
    }

    /// The 1,184-byte ML-KEM-768 encapsulation key a recipient must publish.
    pub fn mlkem_ek_bytes(&self) -> &[u8] {
        &self.ek_bytes
    }

    /// `x25519_hex ":" mlkem768_ek_hex` — 64 + 1 + 2,368 = 2,433 characters.
    pub fn to_hex(&self) -> String {
        format!("{}:{}", hex::encode(self.x.to_bytes()), hex::encode(&self.ek_bytes))
    }

    /// Parse [`Self::to_hex`]'s form, validating both halves.
    pub fn from_hex(s: &str) -> Result<Self, SecretError> {
        let (xh, kh) = s.split_once(':').ok_or(SecretError::Malformed)?;
        let x = parse_pubkey_hex(xh)?;
        Self::from_parts(x.to_bytes(), &hex::decode(kh)?)
    }
}

/// The KDF transcript `ss_x ‖ ss_m ‖ eph_pk ‖ recipient_x_pk ‖ BLAKE3(ek) ‖ ct_m`. Every part has
/// a fixed length (32·5 + 1,088), so the concatenation is unambiguous.
fn transcript(
    ss_x: &[u8; 32],
    ss_m: &[u8; 32],
    eph_pk: &[u8; 32],
    recipient_x_pk: &[u8; 32],
    ek_hash: &[u8; 32],
    ct_m: &[u8],
) -> Vec<u8> {
    let mut t = Vec::with_capacity(32 * 5 + ct_m.len());
    t.extend_from_slice(ss_x);
    t.extend_from_slice(ss_m);
    t.extend_from_slice(eph_pk);
    t.extend_from_slice(recipient_x_pk);
    t.extend_from_slice(ek_hash);
    t.extend_from_slice(ct_m);
    t
}

fn key_nonce(t: &[u8]) -> ([u8; 32], [u8; 12]) {
    let key = blake3::derive_key(KDF_CTX, t);
    let nonce_full = blake3::derive_key(NONCE_CTX, t);
    let mut nonce = [0u8; 12];
    nonce.copy_from_slice(&nonce_full[..12]);
    (key, nonce)
}

fn pq_tag(t: &[u8]) -> u8 {
    blake3::derive_key(VIEW_TAG_PQ_CTX, t)[0]
}

/// The deterministic core: the ephemeral X25519 secret and ML-KEM randomness `m` are inputs.
/// Production callers go through [`seal_hybrid768_with_view_tag`], which draws both from the OS
/// RNG; the core is separate so golden vectors can pin the exact bytes across clients.
fn seal_core(
    plaintext: &[u8],
    recipient: &HybridPublicKey768,
    eph_secret: [u8; 32],
    m: [u8; 32],
    rule: ViewTagRule,
) -> (SealedEnvelope, u8) {
    let eph_sk = StaticSecret::from(eph_secret);
    let eph_pk = PublicKey::from(&eph_sk);
    let mut ss_x = eph_sk.diffie_hellman(&recipient.x).to_bytes();
    drop(eph_sk); // zeroized on drop → forward secrecy for the X25519 leg

    let (ct_m, ss_m_arr) = recipient.ek.encapsulate_deterministic(&B32::from(m));
    let mut ss_m: [u8; 32] = ss_m_arr.into();

    let rx = recipient.x.to_bytes();
    let mut t = transcript(&ss_x, &ss_m, eph_pk.as_bytes(), &rx, &recipient.ek_hash, ct_m.as_slice());
    let tag = match rule {
        // byte-identical to today's tag: SIGIL's existing scanner keeps working
        ViewTagRule::X25519 => view_tag_from(&ss_x, eph_pk.as_bytes(), &rx),
        ViewTagRule::Hybrid => pq_tag(&t),
    };
    let (mut key, nonce) = key_nonce(&t);
    t.zeroize();
    ss_x.zeroize();
    ss_m.zeroize();

    let ct = ChaCha20Poly1305::new(Key::from_slice(&key))
        .encrypt(Nonce::from_slice(&nonce), Payload { msg: plaintext, aad: SUITE_HYBRID768.as_bytes() })
        .expect("ChaCha20Poly1305 encrypt is infallible for valid key/nonce");
    key.zeroize();

    let env = SealedEnvelope {
        v: 1,
        suite: SUITE_HYBRID768.to_string(),
        eph_pk: hex::encode(eph_pk.to_bytes()),
        ct: hex::encode(ct),
        kem_ct: Some(hex::encode(ct_m.as_slice())),
    };
    (env, tag)
}

/// Seal `plaintext` to a hybrid recipient, plus a one-byte view tag computed under `rule`.
/// Readable only by an adversary who breaks BOTH X25519 and ML-KEM-768.
pub fn seal_hybrid768_with_view_tag(
    plaintext: &[u8],
    recipient: &HybridPublicKey768,
    rule: ViewTagRule,
) -> (SealedEnvelope, u8) {
    let mut eph = [0u8; 32];
    let mut m = [0u8; 32];
    OsRng.fill_bytes(&mut eph);
    OsRng.fill_bytes(&mut m);
    let out = seal_core(plaintext, recipient, eph, m, rule);
    eph.zeroize();
    m.zeroize();
    out
}

/// [`seal_hybrid768_with_view_tag`] with the default ([`ViewTagRule::X25519`]) tag dropped.
pub fn seal_hybrid768(plaintext: &[u8], recipient: &HybridPublicKey768) -> SealedEnvelope {
    seal_hybrid768_with_view_tag(plaintext, recipient, ViewTagRule::X25519).0
}

/// Parse and length-check an envelope's ML-KEM ciphertext.
fn kem_ct_of(env: &SealedEnvelope) -> Result<Vec<u8>, SecretError> {
    let raw = hex::decode(env.kem_ct.as_ref().ok_or(SecretError::Malformed)?)?;
    if raw.len() != MLKEM768_CT_LEN {
        return Err(SecretError::Malformed);
    }
    Ok(raw)
}

/// Both shared secrets for `id` from `(eph_pk, ct_m)`. ML-KEM decapsulation uses implicit
/// rejection: a mauled `ct_m` yields an unrelated `ss_m` (never an error), so the AEAD fails.
fn shared_secrets(id: &HybridIdentity768, eph_pk: &PublicKey, ct_m: &[u8]) -> Result<([u8; 32], [u8; 32]), SecretError> {
    let ct = Array::try_from(ct_m).map_err(|_| SecretError::Malformed)?;
    let ss_x = id.x.dh(eph_pk);
    let ss_m: [u8; 32] = id.dk.decapsulate(&ct).into();
    Ok((ss_x, ss_m))
}

fn open_with_aad(env: &SealedEnvelope, id: &HybridIdentity768, aad: &[u8]) -> Result<Vec<u8>, SecretError> {
    if env.suite != SUITE_HYBRID768 {
        return Err(SecretError::Suite(env.suite.clone()));
    }
    let eph_pk = parse_pubkey_hex(&env.eph_pk)?;
    let ct = hex::decode(&env.ct)?;
    let ct_m = kem_ct_of(env)?;
    let (mut ss_x, mut ss_m) = shared_secrets(id, &eph_pk, &ct_m)?;
    let rx = id.x.public_key().to_bytes();
    let mut t = transcript(&ss_x, &ss_m, eph_pk.as_bytes(), &rx, &id.ek_hash, &ct_m);
    ss_x.zeroize();
    ss_m.zeroize();
    let (mut key, nonce) = key_nonce(&t);
    t.zeroize();
    let pt = ChaCha20Poly1305::new(Key::from_slice(&key))
        .decrypt(Nonce::from_slice(&nonce), Payload { msg: &ct, aad })
        .map_err(|_| SecretError::Open);
    key.zeroize();
    pt
}

/// Open a [`SUITE_HYBRID768`] envelope. Errors: [`SecretError::Suite`] (another suite),
/// [`SecretError::Malformed`] (missing / wrong-length ML-KEM ciphertext), [`SecretError::Open`]
/// (wrong recipient, or any change to `eph_pk`, `ct` or `kem_ct`).
pub fn open_hybrid768(env: &SealedEnvelope, id: &HybridIdentity768) -> Result<Vec<u8>, SecretError> {
    open_with_aad(env, id, SUITE_HYBRID768.as_bytes())
}

/// The [`ViewTagRule::X25519`] tag `id` expects for `eph_pk` — identical to [`crate::view_tag`]
/// with [`HybridIdentity768::x25519`], so one scan serves old and hybrid envelopes.
pub fn view_tag_hybrid768(id: &HybridIdentity768, eph_pk: &PublicKey) -> u8 {
    crate::view_tag(&id.x, eph_pk)
}

/// The [`ViewTagRule::Hybrid`] tag `id` expects. Needs the envelope's ML-KEM ciphertext (1,088
/// bytes) and costs one decapsulation — that is the price of a tag a quantum attacker cannot link.
pub fn view_tag_hybrid768_pq(id: &HybridIdentity768, eph_pk: &PublicKey, kem_ct: &[u8]) -> Result<u8, SecretError> {
    if kem_ct.len() != MLKEM768_CT_LEN {
        return Err(SecretError::Malformed);
    }
    let (mut ss_x, mut ss_m) = shared_secrets(id, eph_pk, kem_ct)?;
    let mut t = transcript(&ss_x, &ss_m, eph_pk.as_bytes(), &id.x.public_key().to_bytes(), &id.ek_hash, kem_ct);
    let tag = pq_tag(&t);
    t.zeroize();
    ss_x.zeroize();
    ss_m.zeroize();
    Ok(tag)
}

/// The envelope's JSON with the view tag appended as the LAST field, exactly as SIGIL's
/// `note_cipher::seal_tagged` writes it (`{…,"ct":"…","kem_ct":"…","vt":"ab"}`) — the envelope's
/// own bytes and field order untouched. [`ViewTagRule::Hybrid`] uses the `"vtq"` field instead.
pub fn to_tagged_json(env: &SealedEnvelope, tag: u8, rule: ViewTagRule) -> Result<String, SecretError> {
    let json = serde_json::to_string(env)?;
    let body = json.strip_suffix('}').ok_or(SecretError::Malformed)?;
    Ok(format!("{body},\"{}\":\"{tag:02x}\"}}", rule.field()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{open, parse_pubkey_hex, seal, seal_with_view_tag, view_tag, SUITE_X25519};

    /// SIGIL's v7 note plaintext: 8 magic + 8 value + 32 blinding + 2 memo_len + 512 memo.
    const V7_PLAINTEXT_LEN: usize = 8 + 8 + 32 + 2 + 512;
    /// SIGIL's door limit on one published ciphertext string (`MAX_NOTE_CIPHERTEXT_LEN`).
    const SIGIL_MAX_NOTE_CIPHERTEXT_LEN: usize = 4096;

    fn v7_like_plaintext() -> Vec<u8> {
        let mut p = vec![0u8; V7_PLAINTEXT_LEN];
        p[..8].copy_from_slice(b"SIGILNT7");
        for (i, b) in p.iter_mut().enumerate().skip(8) {
            *b = (i * 31 % 251) as u8; // a full-width memo: worst case = every case (fixed width)
        }
        p
    }

    fn flip_hex(h: &str, byte: usize) -> String {
        let mut b = hex::decode(h).unwrap();
        b[byte] ^= 0x01;
        hex::encode(b)
    }

    #[test]
    fn roundtrip_v7_sized_plaintext() {
        let bob = HybridIdentity768::generate();
        let pt = v7_like_plaintext();
        let env = seal_hybrid768(&pt, &bob.public());
        assert_eq!(env.suite, SUITE_HYBRID768);
        assert_eq!(env.v, 1);
        assert_eq!(hex::decode(env.kem_ct.as_ref().unwrap()).unwrap().len(), MLKEM768_CT_LEN);
        assert_eq!(open_hybrid768(&env, &bob).unwrap(), pt);
        // and through JSON, as it travels
        let back: SealedEnvelope = serde_json::from_str(&serde_json::to_string(&env).unwrap()).unwrap();
        assert_eq!(open_hybrid768(&back, &bob).unwrap(), pt);
        assert_eq!(open_hybrid768(&seal_hybrid768(b"", &bob.public()), &bob).unwrap(), b"");
    }

    #[test]
    fn wrong_recipient_fails() {
        let bob = HybridIdentity768::generate();
        let carol = HybridIdentity768::generate();
        let env = seal_hybrid768(b"for bob", &bob.public());
        assert!(matches!(open_hybrid768(&env, &carol), Err(SecretError::Open)));
    }

    #[test]
    fn tampered_mlkem_ciphertext_fails() {
        let bob = HybridIdentity768::generate();
        let env = seal_hybrid768(b"bind ct_m", &bob.public());
        for byte in [0, 547, MLKEM768_CT_LEN - 1] {
            let mut e = env.clone();
            e.kem_ct = Some(flip_hex(e.kem_ct.as_ref().unwrap(), byte));
            assert!(matches!(open_hybrid768(&e, &bob), Err(SecretError::Open)), "flip at {byte}");
        }
        // wrong length / missing is refused before any decapsulation
        let mut short = env.clone();
        short.kem_ct = Some(short.kem_ct.as_ref().unwrap()[2..].to_string());
        assert!(matches!(open_hybrid768(&short, &bob), Err(SecretError::Malformed)));
        let mut none = env.clone();
        none.kem_ct = None;
        assert!(matches!(open_hybrid768(&none, &bob), Err(SecretError::Malformed)));
        assert_eq!(open_hybrid768(&env, &bob).unwrap(), b"bind ct_m", "control: the untouched one opens");
    }

    #[test]
    fn tampered_eph_pk_and_aead_ciphertext_fail() {
        let bob = HybridIdentity768::generate();
        let env = seal_hybrid768(b"bind eph", &bob.public());
        let mut e = env.clone();
        e.eph_pk = flip_hex(&e.eph_pk, 0);
        assert!(matches!(open_hybrid768(&e, &bob), Err(SecretError::Open)));
        let mut c = env.clone();
        c.ct = flip_hex(&c.ct, 3);
        assert!(matches!(open_hybrid768(&c, &bob), Err(SecretError::Open)));
    }

    #[test]
    fn tampered_suite_and_aad_fail() {
        let bob = HybridIdentity768::generate();
        let env = seal_hybrid768(b"aad", &bob.public());
        // the suite string is checked first …
        let mut s = env.clone();
        s.suite = "x25519+mlkem1024-chacha20poly1305-blake3".into();
        assert!(matches!(open_hybrid768(&s, &bob), Err(SecretError::Suite(_))));
        // … and it is ALSO the AEAD's associated data: the same bytes under any other aad fail.
        for aad in [&b""[..], SUITE_X25519.as_bytes(), b"x25519+mlkem768-chacha20poly1305-blake3 "] {
            assert!(matches!(open_with_aad(&env, &bob, aad), Err(SecretError::Open)), "aad {aad:?}");
        }
        assert!(open_with_aad(&env, &bob, SUITE_HYBRID768.as_bytes()).is_ok(), "control");
        // a downgrade (drop kem_ct, relabel as X25519-only) does not open as a classic envelope
        let mut d = env.clone();
        d.suite = SUITE_X25519.into();
        d.kem_ct = None;
        assert!(matches!(open(&d, bob.x25519()), Err(SecretError::Open)));
    }

    #[test]
    fn same_seed_same_keys_different_seed_different_keys() {
        let a1 = HybridIdentity768::from_seed(&[7u8; 32]);
        let a2 = HybridIdentity768::from_seed(&[7u8; 32]);
        let b = HybridIdentity768::from_seed(&[8u8; 32]);
        assert_eq!(a1.public().to_hex(), a2.public().to_hex());
        assert_eq!(a1.x25519().to_sk_bytes(), a2.x25519().to_sk_bytes());
        assert_ne!(a1.public().x.to_bytes(), b.public().x.to_bytes());
        assert_ne!(a1.public().mlkem_ek_bytes(), b.public().mlkem_ek_bytes());
        assert_eq!(a1.public().mlkem_ek_bytes().len(), MLKEM768_EK_LEN);
        // the X25519 and ML-KEM halves come from distinct contexts: not the raw seed, not each other
        assert_ne!(a1.x25519().to_sk_bytes(), [7u8; 32]);
        // the restore property: seal to one instance, drop it, a fresh restore reads it
        let env = seal_hybrid768(b"restored from words", &a1.public());
        drop(a1);
        assert_eq!(open_hybrid768(&env, &a2).unwrap(), b"restored from words");
        assert!(matches!(open_hybrid768(&env, &b), Err(SecretError::Open)));
    }

    #[test]
    fn existing_delivery_key_can_be_kept() {
        let x = SecretIdentity::generate();
        let id = HybridIdentity768::from_x25519_and_seed(x.to_sk_bytes(), &[9u8; 32]);
        assert_eq!(id.public().x.to_bytes(), x.public_key().to_bytes());
        let same_kem = HybridIdentity768::from_x25519_and_seed(SecretIdentity::generate().to_sk_bytes(), &[9u8; 32]);
        assert_eq!(id.public().mlkem_ek_bytes(), same_kem.public().mlkem_ek_bytes());
        let env = seal_hybrid768(b"kept", &id.public());
        assert_eq!(open_hybrid768(&env, &id).unwrap(), b"kept");
    }

    #[test]
    fn old_suite_envelopes_still_open_through_the_existing_api() {
        let id = HybridIdentity768::from_seed(&[3u8; 32]);
        let x_pk = id.public().x;
        let (old, tag) = seal_with_view_tag(b"sealed before PQ", &x_pk);
        assert_eq!(old.suite, SUITE_X25519);
        assert_eq!(open(&old, id.x25519()).unwrap(), b"sealed before PQ");
        assert_eq!(view_tag(id.x25519(), &parse_pubkey_hex(&old.eph_pk).unwrap()), tag);
        assert_eq!(open(&seal(b"plain", &x_pk), id.x25519()).unwrap(), b"plain");
        // the two openers keep to their own suite
        assert!(matches!(open_hybrid768(&old, &id), Err(SecretError::Suite(_))));
        let new = seal_hybrid768(b"new", &id.public());
        assert!(matches!(open(&new, id.x25519()), Err(SecretError::Suite(_))), "an old reader says 'not mine', never garbage");
    }

    #[test]
    fn malformed_recipient_keys_are_refused() {
        let good = HybridIdentity768::generate().public();
        assert!(matches!(HybridPublicKey768::from_parts(good.x.to_bytes(), &good.mlkem_ek_bytes()[1..]), Err(SecretError::Malformed)));
        // coefficients 0xFFF ≥ q = 3329: fails the FIPS 203 §7.2 modulus check
        assert!(matches!(HybridPublicKey768::from_parts(good.x.to_bytes(), &[0xFF; MLKEM768_EK_LEN]), Err(SecretError::Malformed)));
        let parsed = HybridPublicKey768::from_hex(&good.to_hex()).unwrap();
        assert_eq!(parsed.mlkem_ek_bytes(), good.mlkem_ek_bytes());
        assert_eq!(good.to_hex().len(), 64 + 1 + 2 * MLKEM768_EK_LEN);
    }

    #[test]
    fn x25519_rule_tag_is_todays_tag_and_matches_for_the_recipient() {
        let alice = HybridIdentity768::generate();
        for _ in 0..64 {
            let (env, tag) = seal_hybrid768_with_view_tag(b"t", &alice.public(), ViewTagRule::X25519);
            let eph = parse_pubkey_hex(&env.eph_pk).unwrap();
            assert_eq!(view_tag_hybrid768(&alice, &eph), tag);
            assert_eq!(view_tag(alice.x25519(), &eph), tag, "SIGIL's existing may_be_ours must keep working");
        }
    }

    #[test]
    fn hybrid_rule_tag_matches_for_the_recipient_and_is_uniform_for_strangers() {
        let alice = HybridIdentity768::generate();
        let bob = HybridIdentity768::generate();
        let n = 2048;
        let (mut stranger_hits, mut same_as_x_rule) = (0, 0);
        for _ in 0..n {
            let (env, tag) = seal_hybrid768_with_view_tag(b"t", &alice.public(), ViewTagRule::Hybrid);
            let eph = parse_pubkey_hex(&env.eph_pk).unwrap();
            let ctm = hex::decode(env.kem_ct.as_ref().unwrap()).unwrap();
            assert_eq!(view_tag_hybrid768_pq(&alice, &eph, &ctm).unwrap(), tag);
            if view_tag_hybrid768_pq(&bob, &eph, &ctm).unwrap() == tag {
                stranger_hits += 1;
            }
            if view_tag_hybrid768(&alice, &eph) == tag {
                same_as_x_rule += 1;
            }
        }
        // expected 8 each (n/256); 0..=30 is far from any bias toward matching
        assert!(stranger_hits <= 30, "stranger matched {stranger_hits} of {n}");
        assert!(same_as_x_rule <= 30, "the two rules are domain-separated ({same_as_x_rule} of {n} equal)");
    }

    /// The documented property, demonstrated: an attacker who has broken X25519 (holds the
    /// recipient's X25519 SECRET) but not ML-KEM can link X25519-rule tags, cannot link
    /// hybrid-rule tags, and cannot read either.
    #[test]
    fn x25519_breaker_can_link_x_rule_tags_but_read_nothing() {
        let seed = [42u8; 32];
        let victim = HybridIdentity768::from_seed(&seed);
        let attacker = HybridIdentity768::from_x25519_and_seed(x25519_secret_from(&seed), &[0xAA; 32]);
        assert_eq!(attacker.public().x.to_bytes(), victim.public().x.to_bytes(), "attacker holds the X25519 secret");
        let n = 512;
        let (mut linked_x, mut linked_pq) = (0, 0);
        for _ in 0..n {
            let (ex, tx) = seal_hybrid768_with_view_tag(b"amount+memo", &victim.public(), ViewTagRule::X25519);
            if view_tag(attacker.x25519(), &parse_pubkey_hex(&ex.eph_pk).unwrap()) == tx {
                linked_x += 1;
            }
            assert!(matches!(open_hybrid768(&ex, &attacker), Err(SecretError::Open)), "never readable");
            let (eq, tq) = seal_hybrid768_with_view_tag(b"amount+memo", &victim.public(), ViewTagRule::Hybrid);
            let ctm = hex::decode(eq.kem_ct.as_ref().unwrap()).unwrap();
            if view_tag_hybrid768_pq(&attacker, &parse_pubkey_hex(&eq.eph_pk).unwrap(), &ctm).unwrap() == tq {
                linked_pq += 1;
            }
            assert!(matches!(open_hybrid768(&eq, &attacker), Err(SecretError::Open)));
        }
        assert_eq!(linked_x, n, "X25519 rule: every envelope linkable by an X25519 breaker");
        assert!(linked_pq <= 12, "hybrid rule: chance only (expected 2 of {n}, got {linked_pq})");
    }

    /// Mirror of SIGIL's door + g3 chain rule as of sigil 5b1b033f (`note_cipher::tag_view` /
    /// `is_tagged_envelope`, `sigil-api` `MAX_NOTE_CIPHERTEXT_LEN` check). A mirror, not the real
    /// thing: the real check must be re-run in sigil-shield once this crate is on its path.
    fn sigil_door_would_accept(ct: &str) -> bool {
        #[derive(serde::Deserialize)]
        struct TagFields {
            eph_pk: String,
            #[serde(default)]
            vt: Option<String>,
        }
        let Ok(f) = serde_json::from_str::<TagFields>(ct) else { return false };
        let eph_ok = hex::decode(&f.eph_pk).map(|k| k.len() == 32).unwrap_or(false);
        let vt_ok = f.vt.and_then(|h| hex::decode(h).ok()).map(|b| b.len() == 1).unwrap_or(false);
        ct.len() <= SIGIL_MAX_NOTE_CIPHERTEXT_LEN && eph_ok && vt_ok && serde_json::from_str::<SealedEnvelope>(ct).is_ok()
    }

    #[test]
    fn v7_envelope_with_view_tag_fits_sigils_4096_byte_door() {
        let bob = HybridIdentity768::generate();
        let pt = v7_like_plaintext();
        let (env, tag) = seal_hybrid768_with_view_tag(&pt, &bob.public(), ViewTagRule::X25519);
        let json = to_tagged_json(&env, tag, ViewTagRule::X25519).unwrap();
        // today's X25519-only v7 envelope, built the way sigil-shield's seal_tagged builds it
        let (old, otag) = seal_with_view_tag(&pt, &bob.public().x);
        let old_json = to_tagged_json(&old, otag, ViewTagRule::X25519).unwrap();
        println!(
            "v7 envelope sizes (562-byte plaintext, tag appended): X25519-only {} B, X25519+ML-KEM-768 {} B (+{} B), limit {} B, headroom {} B",
            old_json.len(),
            json.len(),
            json.len() - old_json.len(),
            SIGIL_MAX_NOTE_CIPHERTEXT_LEN,
            SIGIL_MAX_NOTE_CIPHERTEXT_LEN - json.len()
        );
        assert_eq!(old_json.len(), 1298, "matches a real v7 envelope on g3 today (1,298 bytes)");
        // every part has a fixed width, so the size is exact, not a range
        assert_eq!(json.len(), 3495, "1298 + 9 (suite name) + 11 (,\"kem_ct\":\") + 2176 hex + 1");
        assert!(json.len() <= SIGIL_MAX_NOTE_CIPHERTEXT_LEN);
        assert!(json.ends_with(&format!(",\"vt\":\"{tag:02x}\"}}")));
        assert!(sigil_door_would_accept(&json), "mirror of the g3 door/chain rule accepts it");
        assert!(sigil_door_would_accept(&old_json), "control: today's envelope is accepted");
        // the tagged JSON is still a normal envelope for the opener
        let back: SealedEnvelope = serde_json::from_str(&json).unwrap();
        assert_eq!(open_hybrid768(&back, &bob).unwrap(), pt);
        // the hybrid-rule tag travels as "vtq", which today's door does NOT accept (needs a door change)
        let (envq, tq) = seal_hybrid768_with_view_tag(&pt, &bob.public(), ViewTagRule::Hybrid);
        let jq = to_tagged_json(&envq, tq, ViewTagRule::Hybrid).unwrap();
        assert_eq!(jq.len(), 3496);
        assert!(!sigil_door_would_accept(&jq));
    }

    /// NEGATIVE CONTROL that must fail the 4,096 budget: the same envelope shape with an
    /// ML-KEM-1024 ciphertext (1,568 bytes, real encapsulation) is over SIGIL's limit. If this
    /// assertion ever passes the other way, the size test above is not measuring anything.
    #[test]
    fn negative_control_mlkem1024_does_not_fit() {
        use ml_kem::{DecapsulationKey1024, Seed};
        let dk = DecapsulationKey1024::from_seed(Seed::from([5u8; 64]));
        let (ct1024, _ss) = dk.encapsulation_key().encapsulate_deterministic(&B32::from([6u8; 32]));
        assert_eq!(ct1024.as_slice().len(), 1568);
        let bob = HybridIdentity768::generate();
        let (mut env, tag) = seal_hybrid768_with_view_tag(&v7_like_plaintext(), &bob.public(), ViewTagRule::X25519);
        env.suite = "x25519+mlkem1024-chacha20poly1305-blake3".into();
        env.kem_ct = Some(hex::encode(ct1024.as_slice()));
        let json = to_tagged_json(&env, tag, ViewTagRule::X25519).unwrap();
        println!("negative control: the same v7 envelope with ML-KEM-1024 = {} B (limit {})", json.len(), SIGIL_MAX_NOTE_CIPHERTEXT_LEN);
        assert!(json.len() > SIGIL_MAX_NOTE_CIPHERTEXT_LEN, "ML-KEM-1024 must NOT fit ({} B)", json.len());
        assert!(!sigil_door_would_accept(&json));
    }

    /// Golden vectors: fixed seed, fixed ephemeral, fixed ML-KEM randomness → fixed bytes.
    /// SELF-GENERATED on 2026-12-04 (not an external KAT): they pin this construction so that any
    /// change to a context string, the transcript order, the key derivation or the ml-kem version
    /// shows up as a failing test, and so other clients can check they derive the same bytes.
    #[test]
    fn golden_vectors() {
        let id = HybridIdentity768::from_seed(&[0x11; 32]);
        let pubhash = blake3::hash(id.public().to_hex().as_bytes()).to_hex().to_string();
        let (env, tx) = seal_core(b"golden", &id.public(), [0x22; 32], [0x33; 32], ViewTagRule::X25519);
        let (_, tq) = seal_core(b"golden", &id.public(), [0x22; 32], [0x33; 32], ViewTagRule::Hybrid);
        let envhash = blake3::hash(serde_json::to_string(&env).unwrap().as_bytes()).to_hex().to_string();
        println!("golden: pub {pubhash} env {envhash} vt {tx:02x} vtq {tq:02x}");
        assert_eq!(open_hybrid768(&env, &id).unwrap(), b"golden");
        assert_eq!(pubhash, GOLDEN_PUB_BLAKE3);
        assert_eq!(envhash, GOLDEN_ENV_BLAKE3);
        assert_eq!((tx, tq), GOLDEN_TAGS);
    }
    const GOLDEN_PUB_BLAKE3: &str = "358c9fed50eac7c29ff6cbacb8b45515b09c5f60310451743b622651c269ed77";
    const GOLDEN_ENV_BLAKE3: &str = "ebbcac7cb47918c9414216b725ed086abab9f9516fe962f5325749675cfd3a03";
    const GOLDEN_TAGS: (u8, u8) = (0x3c, 0xea);

    fn sha256_hex(b: &[u8]) -> String {
        use sha2::Digest;
        hex::encode(sha2::Sha256::digest(b))
    }

    /// EXTERNAL known answers for the two ML-KEM calls this module makes, so "seed → key" and
    /// "encapsulate with given randomness" are standard FIPS 203 — any other conforming library
    /// derives the same key from the same 64-byte seed. Expected values were extracted with
    /// Python from the source files, not computed by this code:
    /// * NIST ACVP ML-KEM-keyGen-FIPS203 internalProjection.json @65370b86, ML-KEM-768 tcId 26;
    /// * NIST ACVP ML-KEM-encapDecap-FIPS203 internalProjection.json @65370b86, ML-KEM-768
    ///   encapsulation tcId 26 (its `ek` is testdata/acvp_mlkem768_encap_tc26_ek.hex);
    /// * IETF LAMPS example key (seed 00..3f), as shipped in ml-kem 0.3.4's tests/examples.
    #[test]
    fn mlkem768_known_answers_nist_acvp_and_ietf() {
        // ACVP keyGen tc 26: (d, z) → ek
        let mut s = [0u8; 64];
        s[..32].copy_from_slice(&hex::decode("E34A701C4C87582F42264EE422D3C684D97611F2523EFE0C998AF05056D693DC").unwrap());
        s[32..].copy_from_slice(&hex::decode("A85768F3486BD32A01BF9A8F21EA938E648EAE4E5448C34C3EB88820B159EEDD").unwrap());
        let dk = DecapsulationKey768::from_seed(Seed::from(s));
        assert_eq!(sha256_hex(&dk.encapsulation_key().to_bytes()), "7799c9d8eef172aa78c073514f2f039c240de8c5cb61bca82ba0bc46041ce279");
        // ACVP encapsulation tc 26: (ek, m) → (c, k)
        let ek_hex = include_str!("../testdata/acvp_mlkem768_encap_tc26_ek.hex").trim();
        let pk = HybridPublicKey768::from_parts([9u8; 32], &hex::decode(ek_hex).unwrap()).unwrap();
        let m: [u8; 32] = hex::decode("2CE74AD291133518FE60C7DF5D251B9D82ADD48462FF505C6E547E949E6B6BF7").unwrap().try_into().unwrap();
        let (c, k) = pk.ek.encapsulate_deterministic(&B32::from(m));
        assert_eq!(sha256_hex(c.as_slice()), "ac57163b80ead205b8323e1402b8ca66bece40d8df9994b12d43bbb4f6e19bf4");
        assert_eq!(hex::encode_upper(k.as_slice()), "2696D28E9C61C2A01CE9B1608DCB9D292785A0CD58EFB7FE13B1DE95F0DB55B3");
        // IETF LAMPS example: seed 00..3f → ek
        let seed: [u8; 64] = core::array::from_fn(|i| i as u8);
        let dk = DecapsulationKey768::from_seed(Seed::from(seed));
        assert_eq!(sha256_hex(&dk.encapsulation_key().to_bytes()), "0b7934c83125c788995e2ba6bd761e33046b3e40571be53e023309a29f398cc9");
        // and the round trip closes: the decapsulated key equals the encapsulated one
        let (c2, k2) = dk.encapsulation_key().encapsulate_deterministic(&B32::from([0x5a; 32]));
        assert_eq!(dk.decapsulate(&c2), k2);
    }

    /// Timing + scan cost. `#[ignore]`d: run with
    /// `fluxc test -p flux-swarm-secret --features pq768 --release -- --ignored --nocapture --test-threads=1 bench_`
    #[test]
    #[ignore]
    fn bench_seal_open_and_scan() {
        use std::time::Instant;
        let median = |mut v: Vec<f64>| {
            v.sort_by(|a, b| a.partial_cmp(b).unwrap());
            v[v.len() / 2]
        };
        let bob = HybridIdentity768::from_seed(&[1u8; 32]);
        let bob_pub = bob.public();
        let pt = v7_like_plaintext();
        let iters = 2000;
        let (mut s_old, mut o_old, mut s_new, mut o_new) = (vec![], vec![], vec![], vec![]);
        for _round in 0..7 {
            let t = Instant::now();
            let olds: Vec<_> = (0..iters).map(|_| seal(&pt, &bob_pub.x)).collect();
            s_old.push(t.elapsed().as_secs_f64() * 1e6 / iters as f64);
            let t = Instant::now();
            for e in &olds {
                assert_eq!(open(e, bob.x25519()).unwrap().len(), pt.len());
            }
            o_old.push(t.elapsed().as_secs_f64() * 1e6 / iters as f64);
            let t = Instant::now();
            let news: Vec<_> = (0..iters).map(|_| seal_hybrid768(&pt, &bob_pub)).collect();
            s_new.push(t.elapsed().as_secs_f64() * 1e6 / iters as f64);
            let t = Instant::now();
            for e in &news {
                assert_eq!(open_hybrid768(e, &bob).unwrap().len(), pt.len());
            }
            o_new.push(t.elapsed().as_secs_f64() * 1e6 / iters as f64);
        }
        println!("BENCH per envelope, 562-byte plaintext, 1 thread, median of 7 rounds x {iters}:");
        println!("  X25519-only   seal {:7.1} us  open {:7.1} us   (all rounds seal {:?})", median(s_old.clone()), median(o_old.clone()), s_old.iter().map(|x| x.round()).collect::<Vec<_>>());
        println!("  +ML-KEM-768   seal {:7.1} us  open {:7.1} us   (all rounds seal {:?} open {:?})", median(s_new.clone()), median(o_new.clone()), s_new.iter().map(|x| x.round()).collect::<Vec<_>>(), o_new.iter().map(|x| x.round()).collect::<Vec<_>>());
        let t = Instant::now();
        for i in 0..200u32 {
            let _ = HybridIdentity768::from_seed(&[i as u8; 32]);
        }
        println!("  identity from seed (X25519 + ML-KEM-768 keygen): {:.1} us", t.elapsed().as_secs_f64() * 1e6 / 200.0);

        // scan cost for one 32,768-note generation, every note a stranger's (the common case)
        let gen = 32_768usize;
        let carol = HybridIdentity768::generate();
        let notes: Vec<_> = (0..gen)
            .map(|_| {
                let (e, t) = seal_hybrid768_with_view_tag(b"x", &carol.public(), ViewTagRule::Hybrid);
                (parse_pubkey_hex(&e.eph_pk).unwrap(), hex::decode(e.kem_ct.unwrap()).unwrap(), t)
            })
            .collect();
        let (mut sx, mut sq) = (vec![], vec![]);
        for _round in 0..3 {
            let t = Instant::now();
            let mut hits = 0usize;
            for (eph, _, tag) in &notes {
                hits += (view_tag_hybrid768(&bob, eph) == *tag) as usize;
            }
            sx.push(t.elapsed().as_secs_f64());
            let t = Instant::now();
            let mut hits_q = 0usize;
            for (eph, ctm, tag) in &notes {
                hits_q += (view_tag_hybrid768_pq(&bob, eph, ctm).unwrap() == *tag) as usize;
            }
            sq.push(t.elapsed().as_secs_f64());
            assert!(hits < 400 && hits_q < 400);
        }
        let raw_x = gen * (32 + 1);
        let raw_q = gen * (32 + MLKEM768_CT_LEN + 1);
        println!("SCAN one generation of {gen} notes, 1 thread, median of 3:");
        println!("  X25519 rule : {:6.2} s CPU, download {} B raw ({:.2} MiB; hex x2)", median(sx), raw_x, raw_x as f64 / 1048576.0);
        println!("  hybrid rule : {:6.2} s CPU, download {} B raw ({:.2} MiB; hex x2)", median(sq), raw_q, raw_q as f64 / 1048576.0);
        println!("  full envelopes for comparison: today 1298 B x {gen} = {:.1} MB, hybrid 3495 B x {gen} = {:.1} MB", 1298.0 * gen as f64 / 1e6, 3495.0 * gen as f64 / 1e6);
    }
}
