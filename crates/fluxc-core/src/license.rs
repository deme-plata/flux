//! The free edition's core limit, and the certificate that lifts it.
//!
//! Decided by the operator on 2026-12-08:
//!   * Flux is free, with every feature.
//!   * For its first [`FULL_SPEED_DAYS`] days on a machine the free edition builds at full speed.
//!   * After that a build runs at most [`FREE_CORES`] jobs at once.
//!   * A "Flux Certified" certificate, a small file signed with the licence key, lifts the limit.
//!
//! What this module is NOT: a lock. Flux is open source (MIT OR Apache-2.0); anyone may build a
//! copy without this file, and plain `cargo` underneath is not limited at all. The limit holds for
//! people who use the published program and play fair. Do not spend effort hardening it.
//!
//! Rules that must hold (each has a test below):
//!   * It never breaks a build. Every failure in here means "free edition", never an error.
//!   * A certificate counts only if its signature verifies against the pinned key, it names this
//!     product, and it has not expired. A changed field, another key or a passed date is refused.
//!   * The limit is applied in ONE place, [`apply_job_cap`] (called from `apply_wrapper_env`,
//!     which every cargo that fluxc starts passes through), plus [`clamp_jobs`] for a typed
//!     `-j` / `--jobs`, which would otherwise override it.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Once, OnceLock};

/// Jobs a free-edition build may run at once when the full-speed period is over.
pub const FREE_CORES: usize = 8;
/// Days of full speed, counted from the first run on this machine (per home directory).
pub const FULL_SPEED_DAYS: u64 = 7;
pub const LICENSE_URL: &str = "https://fluxapp.xyz/license.html";
/// The Control Panel, an extra for Certified users. `fluxc panel` opens it with the certificate.
pub const PANEL_URL: &str = "https://fluxapp.xyz/cockpit/index.html";
/// The certificate format this build understands. It is the first line of the signed text.
pub const FORMAT: &str = "flux-certified/1";
/// Ed25519 public key of the licence key. The private half lives only on the issuing machine
/// (`/root/.config/flux/license-sign.seed`, root-only). A different key from the release key
/// on purpose: issuing a certificate must never be able to sign a release.
pub const FLUX_LICENSE_PUBKEY_HEX: &str =
    "22d12433c8df203009e0679349f7d63a3717153ddd4f7b1e62bac5072406b684";
const SEED_DEFAULT: &str = "/root/.config/flux/license-sign.seed";
const REGISTER_DEFAULT: &str = "/root/.config/flux/license-issued.jsonl";
/// A certificate for every user of this machine (build servers, services without a home).
const MACHINE_CERT: &str = "/etc/flux/certificate.json";
const DAY: u64 = 86_400;

// ── the certificate ─────────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Certificate {
    pub format: String,
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub email: String,
    /// Unix seconds.
    pub issued: u64,
    /// Unix seconds. The certificate is valid while `now < expires`.
    pub expires: u64,
    /// `"all"`, or a number of cores.
    pub cores: String,
    #[serde(default)]
    pub note: String,
    /// 128 hex characters: Ed25519 over [`Certificate::message`].
    #[serde(default)]
    pub sig: String,
}

/// What a valid certificate allows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Grant {
    All,
    Cores(usize),
}

impl Certificate {
    /// The exact bytes that are signed: the fields in a fixed order, one per line. No JSON
    /// canonicalisation to get wrong; a field holding a line break is refused, because it
    /// could move text from one signed field into the next.
    pub fn message(&self) -> Result<Vec<u8>, String> {
        for (k, v) in [
            ("format", &self.format), ("id", &self.id), ("name", &self.name),
            ("email", &self.email), ("cores", &self.cores), ("note", &self.note),
        ] {
            if v.contains('\n') || v.contains('\r') {
                return Err(format!("the certificate's {k} holds a line break"));
            }
        }
        Ok(format!(
            "{}\n{}\n{}\n{}\n{}\n{}\n{}\n{}",
            self.format, self.id, self.name, self.email, self.issued, self.expires, self.cores, self.note
        ).into_bytes())
    }

    fn grant(&self) -> Result<Grant, String> {
        if self.cores == "all" {
            return Ok(Grant::All);
        }
        match self.cores.parse::<usize>() {
            Ok(n) if n >= 1 && self.cores.bytes().all(|b| b.is_ascii_digit()) => Ok(Grant::Cores(n)),
            _ => Err(format!("the certificate's core count {:?} is neither \"all\" nor a number", self.cores)),
        }
    }
}

/// Check a certificate against a public key at time `now`. Pure.
/// The signature is checked BEFORE the date, so "expired" is only ever said of a genuine one.
pub fn verify_with(cert: &Certificate, pubkey_hex: &str, now: u64) -> Result<Grant, String> {
    use ed25519_dalek::{Signature, Verifier, VerifyingKey};
    if cert.format != FORMAT {
        return Err(format!("this is not a {FORMAT} certificate (it says {:?})", cert.format));
    }
    if cert.id.trim().is_empty() || cert.name.trim().is_empty() {
        return Err("the certificate has no id or no name".into());
    }
    let grant = cert.grant()?;
    if cert.expires <= cert.issued {
        return Err("the certificate ends before it begins".into());
    }
    let pk: [u8; 32] = hex::decode(pubkey_hex).ok().and_then(|v| v.try_into().ok())
        .ok_or_else(|| "the licence key built into this program is malformed".to_string())?;
    let sig: [u8; 64] = hex::decode(cert.sig.trim()).ok().and_then(|v| v.try_into().ok())
        .ok_or_else(|| "the certificate's signature is missing or malformed".to_string())?;
    let vk = VerifyingKey::from_bytes(&pk).map_err(|_| "the licence key built into this program is invalid".to_string())?;
    vk.verify(&cert.message()?, &Signature::from_bytes(&sig))
        .map_err(|_| "the certificate's signature does not match: it was changed, or it was not issued by Flux".to_string())?;
    if now >= cert.expires {
        return Err(format!("the certificate expired on {}", ymd(cert.expires)));
    }
    Ok(grant)
}

/// Check against the key built into this program.
pub fn verify(cert: &Certificate, now: u64) -> Result<Grant, String> {
    verify_with(cert, FLUX_LICENSE_PUBKEY_HEX, now)
}

// ── which edition is this? ──────────────────────────────────────────────────────────────

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Edition {
    Certified { id: String, name: String, expires: u64, grant: Grant },
    /// Free, inside the full-speed period.
    FullSpeed { days_left: u64 },
    /// Free, the period is over.
    Limited { cores: usize },
}

impl Edition {
    /// The most jobs a build may run at once. `None` = no limit.
    pub fn job_cap(&self) -> Option<usize> {
        match self {
            Edition::Certified { grant: Grant::All, .. } | Edition::FullSpeed { .. } => None,
            Edition::Certified { grant: Grant::Cores(n), .. } => Some(*n),
            Edition::Limited { cores } => Some(*cores),
        }
    }
}

/// Decide the edition. Pure.
/// `cert`: the result of checking the certificate that was found, if one was found.
/// `first_run`: when this machine first ran Flux; `None` when that could not be read or recorded
/// (then there is no period to count, and the free limit applies).
pub fn decide(cert: Option<Result<(Certificate, Grant), String>>, first_run: Option<u64>, now: u64)
    -> (Edition, Option<String>)
{
    let mut problem = None;
    match cert {
        Some(Ok((c, grant))) => {
            return (Edition::Certified { id: c.id, name: c.name, expires: c.expires, grant }, None);
        }
        Some(Err(e)) => problem = Some(e),
        None => {}
    }
    let period = FULL_SPEED_DAYS * DAY;
    let edition = match first_run {
        // A first run more than a day in the future is not a first run (the clock was moved).
        Some(t) if t <= now.saturating_add(DAY) => {
            let used = now.saturating_sub(t);
            if used < period {
                Edition::FullSpeed { days_left: (period - used + DAY - 1) / DAY }
            } else {
                Edition::Limited { cores: FREE_CORES }
            }
        }
        _ => Edition::Limited { cores: FREE_CORES },
    };
    (edition, problem)
}

/// What to put in `CARGO_BUILD_JOBS`, or `None` to leave the build alone. Pure.
/// `user`: the value the user already set, if any.
pub fn effective_jobs(cap: Option<usize>, ncpu: usize, user: Option<&str>) -> Option<usize> {
    let cap = cap?;
    // What the build would use without us: the user's positive number, else every core.
    let wanted = user.and_then(|s| s.trim().parse::<usize>().ok()).filter(|n| *n >= 1).unwrap_or(ncpu.max(1));
    if wanted > cap { Some(cap) } else { None }
}

/// Lower a typed `-j N` / `-jN` / `--jobs N` / `--jobs=N` to the limit. Pure.
/// Everything after `--` belongs to the program being run and is left alone.
pub fn clamp_jobs_args(args: &[String], cap: Option<usize>) -> Vec<String> {
    let Some(cap) = cap else { return args.to_vec() };
    let lower = |v: &str| -> String {
        match v.parse::<usize>() {
            Ok(n) if n >= 1 && n <= cap => v.to_string(),
            _ => cap.to_string(), // too high, zero, negative, or "default" (= every core)
        }
    };
    let mut out = Vec::with_capacity(args.len());
    let mut i = 0;
    while i < args.len() {
        let a = &args[i];
        if a == "--" {
            out.extend(args[i..].iter().cloned());
            break;
        }
        if a == "-j" || a == "--jobs" {
            out.push(a.clone());
            if let Some(v) = args.get(i + 1) {
                out.push(lower(v));
                i += 2;
                continue;
            }
        } else if let Some(v) = a.strip_prefix("--jobs=") {
            out.push(format!("--jobs={}", lower(v)));
        } else if let Some(v) = a.strip_prefix("-j").filter(|v| !v.is_empty() && !a.starts_with("--")) {
            out.push(format!("-j{}", lower(v.trim_start_matches('='))));
        } else {
            out.push(a.clone());
        }
        i += 1;
    }
    out
}

// ── reading the machine ─────────────────────────────────────────────────────────────────

#[derive(Debug, Clone)]
pub struct Paths {
    /// Certificate files to try, in order. The first valid one wins.
    pub certs: Vec<PathBuf>,
    /// Where the first run is recorded.
    pub stamp: Option<PathBuf>,
}

fn home() -> Option<PathBuf> {
    if let Some(h) = std::env::var_os("HOME").filter(|h| !h.is_empty()) {
        return Some(PathBuf::from(h));
    }
    // A system service started by root has no HOME. Root's home is not a guess.
    #[cfg(unix)]
    if unsafe { libc::geteuid() } == 0 {
        return Some(PathBuf::from("/root"));
    }
    None
}

impl Paths {
    pub fn from_env() -> Self {
        let mut certs = Vec::new();
        if let Some(f) = std::env::var_os("FLUX_LICENSE_FILE").filter(|f| !f.is_empty()) {
            certs.push(PathBuf::from(f));
        }
        let h = home();
        if let Some(h) = &h {
            certs.push(h.join(".flux/license/certificate.json"));
        }
        certs.push(PathBuf::from(MACHINE_CERT));
        Paths { certs, stamp: h.map(|h| h.join(".flux/license/first-run")) }
    }
}

#[derive(Debug, Clone)]
pub struct Status {
    pub edition: Edition,
    /// Why a certificate that was found did not count.
    pub cert_problem: Option<String>,
    /// The certificate file that counted.
    pub cert_path: Option<PathBuf>,
    pub first_run: Option<u64>,
}

fn read_cert(path: &Path) -> Option<Result<Certificate, String>> {
    let text = match std::fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return None,
        Err(e) => return Some(Err(format!("{} could not be read: {e}", path.display()))),
    };
    Some(serde_json::from_str::<Certificate>(&text)
        .map_err(|e| format!("{} is not a certificate file: {e}", path.display())))
}

/// Read (or record) the first run. Never overwrites an existing record.
fn first_run(stamp: Option<&Path>, now: u64) -> Option<u64> {
    let stamp = stamp?;
    if let Ok(t) = std::fs::read_to_string(stamp) {
        return t.trim().parse::<u64>().ok();
    }
    if let Some(dir) = stamp.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    use std::io::Write;
    match std::fs::OpenOptions::new().write(true).create_new(true).open(stamp) {
        Ok(mut f) => f.write_all(now.to_string().as_bytes()).ok().map(|_| now),
        // Another fluxc recorded it between our read and our write: read theirs.
        Err(_) => std::fs::read_to_string(stamp).ok().and_then(|t| t.trim().parse::<u64>().ok()),
    }
}

/// Work out the status from files. Pure in `now`, `paths` and the key; touches only `paths`.
pub fn load_with(now: u64, paths: &Paths, pubkey_hex: &str) -> Status {
    let mut found: Option<Result<(Certificate, Grant), String>> = None;
    let mut cert_path = None;
    for p in &paths.certs {
        match read_cert(p) {
            None => continue,
            Some(Ok(c)) => match verify_with(&c, pubkey_hex, now) {
                Ok(g) => {
                    found = Some(Ok((c, g)));
                    cert_path = Some(p.clone());
                    break;
                }
                Err(e) => { found.get_or_insert(Err(e)); }
            },
            Some(Err(e)) => { found.get_or_insert(Err(e)); }
        }
    }
    let fr = first_run(paths.stamp.as_deref(), now);
    let (edition, cert_problem) = decide(found, fr, now);
    Status { edition, cert_problem, cert_path, first_run: fr }
}

fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

fn ncpu() -> usize {
    std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1)
}

/// This process's status, worked out once.
pub fn status() -> &'static Status {
    static S: OnceLock<Status> = OnceLock::new();
    S.get_or_init(|| load_with(now(), &Paths::from_env(), FLUX_LICENSE_PUBKEY_HEX))
}

// ── applying it ─────────────────────────────────────────────────────────────────────────

/// The testable half of [`apply_job_cap`].
pub fn apply_cap_to(cmd: &mut Command, edition: &Edition, ncpu: usize) {
    // A value set on this command wins over the one inherited from our own environment.
    let on_cmd = cmd.get_envs().find(|(k, _)| *k == "CARGO_BUILD_JOBS")
        .map(|(_, v)| v.map(|v| v.to_string_lossy().into_owned()));
    let user = match on_cmd {
        Some(v) => v,
        None => std::env::var("CARGO_BUILD_JOBS").ok(),
    };
    if let Some(n) = effective_jobs(edition.job_cap(), ncpu, user.as_deref()) {
        cmd.env("CARGO_BUILD_JOBS", n.to_string());
    }
}

/// Apply the limit to a cargo command fluxc is about to start, and say so once.
/// Called from `apply_wrapper_env`. Never fails.
pub fn apply_job_cap(cmd: &mut Command) {
    let st = status();
    let n = ncpu();
    apply_cap_to(cmd, &st.edition, n);
    announce_once(st, n);
}

/// Lower a typed `-j` to the limit of this process's edition.
pub fn clamp_jobs(args: &[String]) -> Vec<String> {
    clamp_jobs_args(args, status().edition.job_cap())
}

/// The one line a build prints about the edition, if there is something to say. Pure.
pub fn line(st: &Status, ncpu: usize) -> Option<String> {
    let mut s = match &st.edition {
        Edition::Certified { .. } => return None,
        Edition::FullSpeed { days_left } => format!(
            "  ⚡ Flux free edition · full speed for {days_left} more day{}, then builds use up to {FREE_CORES} cores and the read-along comes once a day · {LICENSE_URL}",
            if *days_left == 1 { "" } else { "s" }),
        Edition::Limited { cores } if ncpu > *cores => format!(
            "  ⚡ Flux free edition · this build uses {cores} of {ncpu} cores · Certified uses all of them: {LICENSE_URL}"),
        // The machine has no more cores than the free edition may use: nothing changes for it.
        Edition::Limited { .. } => String::new(),
    };
    if let Some(p) = &st.cert_problem {
        if !s.is_empty() { s.push('\n'); }
        s.push_str(&format!("  ⚡ Flux certificate not used: {p}"));
    }
    if s.is_empty() { None } else { Some(s) }
}

fn announce_once(st: &Status, ncpu: usize) {
    static SAID: Once = Once::new();
    SAID.call_once(|| {
        if std::env::var("FLUX_LICENSE_QUIET").map(|v| v == "1").unwrap_or(false) {
            return;
        }
        if let Some(l) = line(st, ncpu) {
            eprintln!("{l}");
        }
    });
}

// ── issuing (the operator's side) ───────────────────────────────────────────────────────

pub struct IssueRequest {
    pub name: String,
    pub email: String,
    pub days: u64,
    pub cores: String,
    pub note: String,
    pub id: Option<String>,
}

fn new_id() -> String {
    use rand::Rng;
    const ABC: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";
    let r: [u8; 10] = rand::thread_rng().gen();
    let mut s = String::from("FLX-");
    for b in r {
        s.push(ABC[(b % 32) as usize] as char);
    }
    s
}

/// Build and sign a certificate with a given key. The testable core of [`issue`].
pub fn issue_with_key(req: &IssueRequest, sk: &ed25519_dalek::SigningKey, now: u64) -> Result<Certificate, String> {
    use ed25519_dalek::Signer;
    if req.name.trim().is_empty() {
        return Err("a certificate needs a name".into());
    }
    if req.days == 0 || req.days > 36_500 {
        return Err("days must be between 1 and 36500".into());
    }
    let mut c = Certificate {
        format: FORMAT.into(),
        id: req.id.clone().filter(|s| !s.trim().is_empty()).unwrap_or_else(new_id),
        name: req.name.trim().to_string(),
        email: req.email.trim().to_string(),
        issued: now,
        expires: now + req.days * DAY,
        cores: req.cores.trim().to_string(),
        note: req.note.trim().to_string(),
        sig: String::new(),
    };
    c.grant()?;
    c.sig = hex::encode(sk.sign(&c.message()?).to_bytes());
    Ok(c)
}

/// Issue a certificate with the licence seed. Refuses a seed that is not the pinned key's:
/// a wrong seed must fail here, on the issuing machine, not at every customer afterwards.
pub fn issue(req: &IssueRequest, seed_path: &str, now: u64) -> Result<Certificate, String> {
    let seed: [u8; 32] = std::fs::read(seed_path)
        .map_err(|e| format!("licence seed {seed_path}: {e}"))?
        .try_into()
        .map_err(|_| format!("licence seed {seed_path} is not 32 bytes"))?;
    let sk = ed25519_dalek::SigningKey::from_bytes(&seed);
    let pk = hex::encode(sk.verifying_key().as_bytes());
    if pk != FLUX_LICENSE_PUBKEY_HEX {
        return Err(format!("licence seed {seed_path} belongs to key {}…, not the pinned {}…; refusing to sign",
            &pk[..8], &FLUX_LICENSE_PUBKEY_HEX[..8]));
    }
    let c = issue_with_key(req, &sk, now)?;
    verify(&c, now)?;
    Ok(c)
}

// ── small helpers ───────────────────────────────────────────────────────────────────────

/// Unix seconds → "2026-12-08" (UTC). Days-to-civil after Howard Hinnant.
pub fn ymd(secs: u64) -> String {
    let z = (secs / DAY) as i64 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + if m <= 2 { 1 } else { 0 };
    format!("{y:04}-{m:02}-{d:02}")
}

/// The status as JSON, for other programs (the control panel reads this).
pub fn status_json(st: &Status, ncpu: usize) -> serde_json::Value {
    let (kind, days_left, cert) = match &st.edition {
        Edition::Certified { id, name, expires, grant } => ("certified", None, Some(serde_json::json!({
            "id": id, "name": name, "expires": expires, "expires_date": ymd(*expires),
            "cores": match grant { Grant::All => "all".to_string(), Grant::Cores(n) => n.to_string() },
        }))),
        Edition::FullSpeed { days_left } => ("free-full-speed", Some(*days_left), None),
        Edition::Limited { .. } => ("free-limited", None, None),
    };
    let cap = st.edition.job_cap();
    serde_json::json!({
        "edition": kind,
        "days_left": days_left,
        "job_cap": cap,
        "machine_cores": ncpu,
        "jobs_this_machine": cap.map(|c| c.min(ncpu)).unwrap_or(ncpu),
        "certificate": cert,
        "certificate_file": st.cert_path.as_ref().map(|p| p.display().to_string()),
        "certificate_problem": st.cert_problem,
        "first_run": st.first_run,
        "first_run_date": st.first_run.map(ymd),
        "free_cores": FREE_CORES,
        "full_speed_days": FULL_SPEED_DAYS,
        "license_key": FLUX_LICENSE_PUBKEY_HEX,
    })
}

/// The Control Panel link for a certificate. The certificate rides in the part of the address
/// after `#`, which a browser never sends to the server; the page checks its signature itself.
pub fn panel_url(cert: &Certificate) -> String {
    format!("{PANEL_URL}#cert={}", hex::encode(serde_json::to_string(cert).unwrap_or_default()))
}

/// `fluxc panel`: open the Control Panel. Returns the exit code.
pub fn cli_panel() -> i32 {
    let st = status();
    let cert = match (&st.edition, &st.cert_path) {
        (Edition::Certified { .. }, Some(p)) => read_cert(p).and_then(|r| r.ok()),
        _ => None,
    };
    let Some(cert) = cert else {
        println!("  The Control Panel isn't finished yet, so it isn't open.");
        return 1;
    };
    // Closed until it is finished. FLUX_PANEL_PREVIEW=1 opens it for whoever is building it.
    if std::env::var("FLUX_PANEL_PREVIEW").ok().as_deref() != Some("1") {
        println!("  The Control Panel isn't finished yet, so it isn't open.");
        return 1;
    }
    let url = panel_url(&cert);
    println!("  ✓ Flux Certified ({}). Your Control Panel:", cert.name);
    println!("  {url}");
    // Open a browser only where there is a screen. On a server the link above is the result.
    let opener = if cfg!(target_os = "macos") {
        Some("open")
    } else if std::env::var_os("DISPLAY").is_some() || std::env::var_os("WAYLAND_DISPLAY").is_some() {
        Some("xdg-open")
    } else {
        None
    };
    if let Some(o) = opener {
        let _ = Command::new(o).arg(&url).stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).spawn();
    }
    0
}

// ── `fluxc license …` ───────────────────────────────────────────────────────────────────

fn opt(args: &[String], key: &str) -> Option<String> {
    args.iter().position(|a| a == key).and_then(|i| args.get(i + 1)).cloned()
}

fn print_status(st: &Status, n: usize) {
    match &st.edition {
        Edition::Certified { id, name, expires, grant } => {
            println!("Flux Certified");
            println!("  certificate  {id}, issued to {name}");
            println!("  valid until  {}", ymd(*expires));
            println!("  cores        {}", match grant { Grant::All => format!("all ({n} on this machine)"), Grant::Cores(c) => format!("up to {c}") });
            if let Some(p) = &st.cert_path { println!("  file         {}", p.display()); }
        }
        Edition::FullSpeed { days_left } => {
            println!("Flux free edition, full-speed period");
            println!("  full speed for {days_left} more day{}; all {n} cores are used", if *days_left == 1 { "" } else { "s" });
            println!("  after that a build uses up to {FREE_CORES} cores");
        }
        Edition::Limited { cores } => {
            println!("Flux free edition");
            if n > *cores {
                println!("  a build uses {cores} of this machine's {n} cores");
            } else {
                println!("  this machine has {n} cores, so the limit of {cores} changes nothing here");
            }
        }
    }
    if let Some(p) = &st.cert_problem {
        println!("  a certificate was found but not used: {p}");
    }
    if !matches!(st.edition, Edition::Certified { .. }) {
        println!("  Certified uses every core: {LICENSE_URL}");
    }
}

/// `fluxc license [status|verify FILE|install FILE|issue …]`. Returns the exit code.
pub fn cli(args: &[String]) -> i32 {
    let sub = args.first().map(String::as_str).unwrap_or("status");
    match sub {
        "status" => {
            let (st, n) = (status(), ncpu());
            if args.iter().any(|a| a == "--json") {
                println!("{}", serde_json::to_string_pretty(&status_json(st, n)).unwrap_or_default());
            } else {
                print_status(st, n);
            }
            0
        }
        "verify" | "install" => {
            let Some(file) = args.get(1) else {
                eprintln!("usage: fluxc license {sub} <certificate-file>");
                return 2;
            };
            let cert = match read_cert(Path::new(file)) {
                None => { eprintln!("  ✗ {file}: no such file"); return 1; }
                Some(Err(e)) => { eprintln!("  ✗ {e}"); return 1; }
                Some(Ok(c)) => c,
            };
            match verify(&cert, now()) {
                Err(e) => { eprintln!("  ✗ not accepted: {e}"); 1 }
                Ok(g) => {
                    println!("  ✓ {} · issued to {} · valid until {} · cores: {}", cert.id, cert.name, ymd(cert.expires),
                        match g { Grant::All => "all".to_string(), Grant::Cores(c) => c.to_string() });
                    if sub == "verify" { return 0; }
                    let Some(dest) = home().map(|h| h.join(".flux/license/certificate.json")) else {
                        eprintln!("  ✗ no home folder to install into; set FLUX_LICENSE_FILE to the certificate instead");
                        return 1;
                    };
                    let text = serde_json::to_string_pretty(&cert).unwrap_or_default();
                    let tmp = dest.with_extension("json.tmp");
                    let done = dest.parent().map(std::fs::create_dir_all).transpose().is_ok()
                        && std::fs::write(&tmp, text).is_ok()
                        && std::fs::rename(&tmp, &dest).is_ok();
                    if done { println!("  ✓ installed: {}", dest.display()); 0 }
                    else { eprintln!("  ✗ could not write {}", dest.display()); 1 }
                }
            }
        }
        "issue" => {
            let Some(name) = opt(args, "--name") else {
                eprintln!("usage: fluxc license issue --name NAME [--email E] [--days 365] [--cores all|N] [--note TEXT] [--id ID] [--seed-file PATH] [-o FILE] [--no-register]");
                return 2;
            };
            let req = IssueRequest {
                name,
                email: opt(args, "--email").unwrap_or_default(),
                days: opt(args, "--days").and_then(|d| d.parse().ok()).unwrap_or(365),
                cores: opt(args, "--cores").unwrap_or_else(|| "all".into()),
                note: opt(args, "--note").unwrap_or_default(),
                id: opt(args, "--id"),
            };
            let seed = opt(args, "--seed-file")
                .or_else(|| std::env::var("FLUX_LICENSE_SEED").ok())
                .unwrap_or_else(|| SEED_DEFAULT.into());
            let cert = match issue(&req, &seed, now()) {
                Ok(c) => c,
                Err(e) => { eprintln!("  ✗ {e}"); return 1; }
            };
            let text = serde_json::to_string_pretty(&cert).unwrap_or_default();
            let out = opt(args, "-o").unwrap_or_else(|| format!("{}.certificate.json", cert.id));
            if let Err(e) = std::fs::write(&out, format!("{text}\n")) {
                eprintln!("  ✗ could not write {out}: {e}");
                return 1;
            }
            // The operator's own list of what was issued. Holds names and e-mail addresses:
            // it stays in the root-only config folder and is never published.
            if !args.iter().any(|a| a == "--no-register") {
                let reg = std::env::var("FLUX_LICENSE_REGISTER").unwrap_or_else(|_| REGISTER_DEFAULT.into());
                use std::io::Write;
                let line = serde_json::to_string(&cert).unwrap_or_default();
                let ok = std::fs::OpenOptions::new().create(true).append(true).open(&reg)
                    .and_then(|mut f| writeln!(f, "{line}")).is_ok();
                if !ok { eprintln!("  ⚠ issued, but the register {reg} could not be written"); }
            }
            println!("  ✓ {} · issued to {} · valid until {} · cores: {} → {out}", cert.id, cert.name, ymd(cert.expires), cert.cores);
            0
        }
        "panel" => cli_panel(),
        _ => {
            eprintln!("usage: fluxc license [status [--json] | verify FILE | install FILE | issue --name NAME …]");
            2
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ed25519_dalek::SigningKey;

    const NOW: u64 = 1_796_727_000; // 2026-12-08

    fn key(b: u8) -> (SigningKey, String) {
        let sk = SigningKey::from_bytes(&[b; 32]);
        let pk = hex::encode(sk.verifying_key().as_bytes());
        (sk, pk)
    }
    fn req(name: &str) -> IssueRequest {
        IssueRequest { name: name.into(), email: "a@example.org".into(), days: 365, cores: "all".into(), note: "order FLX-TEST".into(), id: Some("FLX-TESTTESTAA".into()) }
    }
    fn tmp(tag: &str) -> PathBuf {
        use std::sync::atomic::{AtomicU32, Ordering};
        static N: AtomicU32 = AtomicU32::new(0);
        let d = std::env::temp_dir().join(format!("flux-license-test-{}-{}-{tag}", std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn a_signed_certificate_is_accepted() {
        let (sk, pk) = key(7);
        let c = issue_with_key(&req("Ada"), &sk, NOW).unwrap();
        assert_eq!(verify_with(&c, &pk, NOW), Ok(Grant::All));
        assert_eq!(verify_with(&c, &pk, c.expires - 1), Ok(Grant::All));
        assert_eq!(c.expires - c.issued, 365 * DAY);
    }

    #[test]
    fn every_changed_field_is_refused() {
        let (sk, pk) = key(7);
        let good = issue_with_key(&req("Ada"), &sk, NOW).unwrap();
        let changes: Vec<(&str, Box<dyn Fn(&mut Certificate)>)> = vec![
            ("id", Box::new(|c| c.id = "FLX-OTHEROTHER".into())),
            ("name", Box::new(|c| c.name = "Eve".into())),
            ("email", Box::new(|c| c.email = "eve@example.org".into())),
            ("issued", Box::new(|c| c.issued -= 1)),
            ("expires", Box::new(|c| c.expires += 365 * DAY)),
            ("cores", Box::new(|c| c.cores = "64".into())),
            ("note", Box::new(|c| c.note = "order FLX-OTHER".into())),
        ];
        for (what, f) in changes {
            let mut c = good.clone();
            f(&mut c);
            let r = verify_with(&c, &pk, NOW);
            assert!(matches!(&r, Err(e) if e.contains("signature does not match")), "changed {what}: {r:?}");
        }
        // a field moved across the line boundary must not verify either
        let mut c = good.clone();
        c.name = "Ada\nx".into();
        assert!(verify_with(&c, &pk, NOW).is_err());
    }

    #[test]
    fn another_key_an_expired_date_and_a_wrong_format_are_refused() {
        let (sk, pk) = key(7);
        let (_, other) = key(8);
        let c = issue_with_key(&req("Ada"), &sk, NOW).unwrap();
        assert!(verify_with(&c, &other, NOW).unwrap_err().contains("signature does not match"));
        // signed by a test key, so the key built into the program must refuse it
        assert!(verify(&c, NOW).unwrap_err().contains("signature does not match"));
        assert!(verify_with(&c, &pk, c.expires).unwrap_err().contains("expired on 2027-12-08"));
        let mut w = c.clone();
        w.format = "flux-certified/2".into();
        assert!(verify_with(&w, &pk, NOW).unwrap_err().contains("not a flux-certified/1"));
        let mut s = c.clone();
        s.sig = "zz".into();
        assert!(verify_with(&s, &pk, NOW).unwrap_err().contains("missing or malformed"));
        s.sig = String::new();
        assert!(verify_with(&s, &pk, NOW).is_err());
    }

    #[test]
    fn core_grants_and_bad_requests() {
        let (sk, pk) = key(7);
        let mut r = req("Ada");
        r.cores = "16".into();
        let c = issue_with_key(&r, &sk, NOW).unwrap();
        assert_eq!(verify_with(&c, &pk, NOW), Ok(Grant::Cores(16)));
        for bad in ["0", "-1", "many", "+8", "8 ", ""] {
            let mut r = req("Ada");
            r.cores = bad.into();
            // "8 " is trimmed to "8" by the issuer, which is fine; the rest must fail
            let res = issue_with_key(&r, &sk, NOW);
            if bad == "8 " { assert!(res.is_ok()); } else { assert!(res.is_err(), "cores {bad:?}"); }
        }
        let mut r = req("Ada\nEve");
        assert!(issue_with_key(&r, &sk, NOW).is_err(), "a line break in the name");
        r = req(" ");
        assert!(issue_with_key(&r, &sk, NOW).is_err(), "an empty name");
        r = req("Ada");
        r.days = 0;
        assert!(issue_with_key(&r, &sk, NOW).is_err(), "zero days");
    }

    #[test]
    fn the_pinned_key_is_a_real_key_and_not_the_release_key() {
        let pk: [u8; 32] = hex::decode(FLUX_LICENSE_PUBKEY_HEX).unwrap().try_into().unwrap();
        assert!(ed25519_dalek::VerifyingKey::from_bytes(&pk).is_ok());
        assert_ne!(FLUX_LICENSE_PUBKEY_HEX, "e9b6aecec3531889a49d39e148663187b3bf728ec178429aa75c50580d20d78a");
    }

    #[test]
    fn the_edition_follows_the_calendar() {
        let d = |first: Option<u64>| decide(None, first, NOW).0;
        assert_eq!(d(Some(NOW)), Edition::FullSpeed { days_left: 7 });
        assert_eq!(d(Some(NOW - 1)), Edition::FullSpeed { days_left: 7 });
        assert_eq!(d(Some(NOW - DAY)), Edition::FullSpeed { days_left: 6 });
        assert_eq!(d(Some(NOW - 6 * DAY - 86_399)), Edition::FullSpeed { days_left: 1 });
        assert_eq!(d(Some(NOW - 7 * DAY)), Edition::Limited { cores: FREE_CORES });
        assert_eq!(d(Some(NOW - 400 * DAY)), Edition::Limited { cores: FREE_CORES });
        // no record of a first run, or one from the future: no period to count
        assert_eq!(d(None), Edition::Limited { cores: FREE_CORES });
        assert_eq!(d(Some(NOW + 3 * DAY)), Edition::Limited { cores: FREE_CORES });
        // a small clock difference is not "the future"
        assert_eq!(d(Some(NOW + 60)), Edition::FullSpeed { days_left: 7 });
        // a valid certificate wins over everything; a bad one is reported and changes nothing
        let (sk, _) = key(7);
        let c = issue_with_key(&req("Ada"), &sk, NOW).unwrap();
        let (e, p) = decide(Some(Ok((c.clone(), Grant::All))), Some(NOW - 400 * DAY), NOW);
        assert!(matches!(e, Edition::Certified { .. }) && p.is_none());
        let (e, p) = decide(Some(Err("expired".into())), Some(NOW - 400 * DAY), NOW);
        assert_eq!(e, Edition::Limited { cores: FREE_CORES });
        assert_eq!(p.as_deref(), Some("expired"));
    }

    #[test]
    fn the_cap_only_ever_lowers() {
        assert_eq!(Edition::FullSpeed { days_left: 3 }.job_cap(), None);
        assert_eq!(Edition::Limited { cores: 8 }.job_cap(), Some(8));
        assert_eq!(effective_jobs(None, 48, None), None);
        assert_eq!(effective_jobs(None, 48, Some("64")), None);
        assert_eq!(effective_jobs(Some(8), 48, None), Some(8));
        assert_eq!(effective_jobs(Some(8), 8, None), None, "an 8-core machine is not touched");
        assert_eq!(effective_jobs(Some(8), 4, None), None, "a 4-core machine is not touched");
        assert_eq!(effective_jobs(Some(8), 48, Some("4")), None, "a lower wish is kept");
        assert_eq!(effective_jobs(Some(8), 48, Some("8")), None);
        assert_eq!(effective_jobs(Some(8), 48, Some("64")), Some(8));
        assert_eq!(effective_jobs(Some(8), 4, Some("64")), Some(8));
        for odd in ["0", "-2", "default", "", "lots"] {
            assert_eq!(effective_jobs(Some(8), 48, Some(odd)), Some(8), "CARGO_BUILD_JOBS={odd:?}");
        }
    }

    #[test]
    fn a_typed_jobs_flag_is_lowered_but_nothing_else_is_touched() {
        let v = |s: &[&str]| s.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        let c = |s: &[&str]| clamp_jobs_args(&v(s), Some(8));
        assert_eq!(c(&["-j", "48"]), v(&["-j", "8"]));
        assert_eq!(c(&["--jobs", "48", "--release"]), v(&["--jobs", "8", "--release"]));
        assert_eq!(c(&["--jobs=48"]), v(&["--jobs=8"]));
        assert_eq!(c(&["-j48"]), v(&["-j8"]));
        assert_eq!(c(&["-j", "4"]), v(&["-j", "4"]));
        assert_eq!(c(&["-j8", "-p", "x"]), v(&["-j8", "-p", "x"]));
        assert_eq!(c(&["-j", "default"]), v(&["-j", "8"]));
        assert_eq!(c(&["-j", "0"]), v(&["-j", "8"]));
        assert_eq!(c(&["--jobs=-2"]), v(&["--jobs=8"]));
        assert_eq!(c(&["-j"]), v(&["-j"]), "a dangling flag is cargo's to complain about");
        // after `--` the words belong to the program being run
        assert_eq!(c(&["-p", "x", "--", "-j", "48", "--jobs=99"]), v(&["-p", "x", "--", "-j", "48", "--jobs=99"]));
        // words that merely start alike
        assert_eq!(c(&["--json", "-jobs"]), v(&["--json", "-j8"]));
        assert_eq!(c(&["--jobserver", "--job"]), v(&["--jobserver", "--job"]));
        // no limit: nothing changes
        assert_eq!(clamp_jobs_args(&v(&["-j", "48"]), None), v(&["-j", "48"]));
    }

    #[test]
    fn the_cap_reaches_the_command() {
        let jobs = |cmd: &Command| cmd.get_envs().find(|(k, _)| *k == "CARGO_BUILD_JOBS")
            .and_then(|(_, v)| v.map(|v| v.to_string_lossy().into_owned()));
        let lim = Edition::Limited { cores: 8 };
        let mut c = Command::new("true");
        c.env("CARGO_BUILD_JOBS", "64");
        apply_cap_to(&mut c, &lim, 48);
        assert_eq!(jobs(&c).as_deref(), Some("8"));
        let mut c = Command::new("true");
        c.env("CARGO_BUILD_JOBS", "4");
        apply_cap_to(&mut c, &lim, 48);
        assert_eq!(jobs(&c).as_deref(), Some("4"));
        let mut c = Command::new("true");
        c.env("CARGO_BUILD_JOBS", "64");
        apply_cap_to(&mut c, &Edition::FullSpeed { days_left: 2 }, 48);
        assert_eq!(jobs(&c).as_deref(), Some("64"), "the full-speed period changes nothing");
        let mut c = Command::new("true");
        c.env("CARGO_BUILD_JOBS", "64");
        apply_cap_to(&mut c, &Edition::Certified { id: "x".into(), name: "y".into(), expires: NOW, grant: Grant::All }, 48);
        assert_eq!(jobs(&c).as_deref(), Some("64"), "a certificate changes nothing");
        let mut c = Command::new("true");
        c.env("CARGO_BUILD_JOBS", "64");
        apply_cap_to(&mut c, &Edition::Certified { id: "x".into(), name: "y".into(), expires: NOW, grant: Grant::Cores(16) }, 48);
        assert_eq!(jobs(&c).as_deref(), Some("16"), "a certificate for 16 cores allows 16");
    }

    #[test]
    fn files_decide_the_status() {
        let (sk, pk) = key(7);
        let d = tmp("status");
        let paths = Paths { certs: vec![d.join("home/certificate.json"), d.join("etc/certificate.json")], stamp: Some(d.join("home/first-run")) };
        // 1. a new machine: the first run is recorded, and the period starts
        let st = load_with(NOW, &paths, &pk);
        assert_eq!(st.edition, Edition::FullSpeed { days_left: 7 });
        assert_eq!(std::fs::read_to_string(d.join("home/first-run")).unwrap(), NOW.to_string());
        // 2. later runs read the record and never move it
        let st = load_with(NOW + 3 * DAY, &paths, &pk);
        assert_eq!(st.edition, Edition::FullSpeed { days_left: 4 });
        assert_eq!(std::fs::read_to_string(d.join("home/first-run")).unwrap(), NOW.to_string());
        let st = load_with(NOW + 8 * DAY, &paths, &pk);
        assert_eq!(st.edition, Edition::Limited { cores: FREE_CORES });
        assert!(st.cert_problem.is_none());
        // 3. a certificate lifts the limit
        let c = issue_with_key(&req("Ada"), &sk, NOW).unwrap();
        std::fs::write(d.join("home/certificate.json"), serde_json::to_string(&c).unwrap()).unwrap();
        let st = load_with(NOW + 8 * DAY, &paths, &pk);
        assert!(matches!(st.edition, Edition::Certified { ref name, .. } if name == "Ada"));
        assert_eq!(st.cert_path.as_deref(), Some(d.join("home/certificate.json").as_path()));
        // 4. the same file with one letter changed does not
        let mut bad = c.clone();
        bad.name = "Eve".into();
        std::fs::write(d.join("home/certificate.json"), serde_json::to_string(&bad).unwrap()).unwrap();
        let st = load_with(NOW + 8 * DAY, &paths, &pk);
        assert_eq!(st.edition, Edition::Limited { cores: FREE_CORES });
        assert!(st.cert_problem.as_deref().unwrap().contains("signature does not match"));
        // 5. a valid machine-wide certificate still counts when the personal one is bad
        std::fs::create_dir_all(d.join("etc")).unwrap();
        std::fs::write(d.join("etc/certificate.json"), serde_json::to_string(&c).unwrap()).unwrap();
        let st = load_with(NOW + 8 * DAY, &paths, &pk);
        assert!(matches!(st.edition, Edition::Certified { .. }));
        assert_eq!(st.cert_path.as_deref(), Some(d.join("etc/certificate.json").as_path()));
        // 6. after its last day it stops counting, and the reason is said
        let st = load_with(c.expires, &paths, &pk);
        assert_eq!(st.edition, Edition::Limited { cores: FREE_CORES });
        assert!(st.cert_problem.as_deref().unwrap().contains("signature does not match")
            || st.cert_problem.as_deref().unwrap().contains("expired"));
        // 7. a file that is not a certificate never breaks anything
        std::fs::remove_file(d.join("etc/certificate.json")).unwrap();
        std::fs::write(d.join("home/certificate.json"), "<html>not json</html>").unwrap();
        let st = load_with(NOW + 8 * DAY, &paths, &pk);
        assert_eq!(st.edition, Edition::Limited { cores: FREE_CORES });
        assert!(st.cert_problem.as_deref().unwrap().contains("is not a certificate file"));
        // 8. nowhere to record a first run: the limit applies, nothing fails
        let st = load_with(NOW, &Paths { certs: vec![], stamp: None }, &pk);
        assert_eq!(st.edition, Edition::Limited { cores: FREE_CORES });
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn the_line_says_only_what_is_true() {
        let st = |e: Edition, p: Option<&str>| Status { edition: e, cert_problem: p.map(String::from), cert_path: None, first_run: None };
        assert!(line(&st(Edition::Certified { id: "x".into(), name: "y".into(), expires: NOW, grant: Grant::All }, None), 48).is_none());
        let l = line(&st(Edition::FullSpeed { days_left: 1 }, None), 48).unwrap();
        assert!(l.contains("1 more day,") && l.contains("up to 8 cores"));
        assert!(line(&st(Edition::FullSpeed { days_left: 5 }, None), 48).unwrap().contains("5 more days,"));
        assert!(line(&st(Edition::Limited { cores: 8 }, None), 48).unwrap().contains("8 of 48 cores"));
        assert!(line(&st(Edition::Limited { cores: 8 }, None), 8).is_none(), "nothing to say on a machine the limit does not touch");
        let l = line(&st(Edition::Limited { cores: 8 }, Some("the certificate expired on 2027-12-08")), 4).unwrap();
        assert!(l.contains("certificate not used") && l.contains("expired on 2027-12-08"));
    }

    #[test]
    fn the_panel_link_carries_the_whole_certificate() {
        let (sk, pk) = key(7);
        let c = issue_with_key(&req("Ada"), &sk, NOW).unwrap();
        let url = panel_url(&c);
        let (page, frag) = url.split_once("#cert=").unwrap();
        assert_eq!(page, PANEL_URL);
        let back: Certificate = serde_json::from_slice(&hex::decode(frag).unwrap()).unwrap();
        assert_eq!(back, c);
        assert_eq!(verify_with(&back, &pk, NOW), Ok(Grant::All));
    }

    #[test]
    fn dates() {
        assert_eq!(ymd(0), "1970-01-01");
        assert_eq!(ymd(1_796_247_889), "2026-12-02");
        assert_eq!(ymd(NOW), "2026-12-08");
        assert_eq!(ymd(951_782_400), "2000-02-29");
        assert_eq!(ymd(NOW + 365 * DAY), "2027-12-08");
    }

    #[test]
    fn the_real_seed_is_refused_when_it_is_not_the_pinned_key() {
        let d = tmp("seed");
        let seed = d.join("seed");
        std::fs::write(&seed, [9u8; 32]).unwrap();
        let e = issue(&req("Ada"), seed.to_str().unwrap(), NOW).unwrap_err();
        assert!(e.contains("refusing to sign"), "{e}");
        std::fs::write(&seed, [9u8; 31]).unwrap();
        assert!(issue(&req("Ada"), seed.to_str().unwrap(), NOW).unwrap_err().contains("not 32 bytes"));
        let _ = std::fs::remove_dir_all(&d);
    }
}
