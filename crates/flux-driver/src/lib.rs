// flux-driver — rustc driver integration
//
// v0.17 (rocky-sigil-78, patch 3 of FLUXC_CACHE_GAP.md): real byte-level
// caching of rustc outputs. Before this version, `collect_outputs` stored
// constructed paths like `<crate>.rmeta` that don't match rustc's actual
// output names (`lib<crate>-<hash>.rmeta`), so cache entries arrived with
// empty `outputs` maps — useless for restore. And `apply_cached_outputs`
// only wrote a stub `.d` marker. Both fixed here.
//
// New layout (v0.36: rooted in the SHARED flux_cache::cache_dir(), i.e.
// $HOME/.flux/cache by default / FLUX_CACHE_DIR override — no longer under
// the workspace's target/, so `rm -rf target` keeps the cache):
//
//   <cache_dir>/blobs/<source_hash>/
//       lib<crate>-<rustc-hash>.rmeta    ← byte copy of rustc's output
//       lib<crate>-<rustc-hash>.rlib     ← byte copy
//
// `collect_outputs` scans --out-dir AFTER rustc ran, finds files matching
// the crate name + recognised extensions, copies them to the blob dir,
// and stores the file names (relative) in CacheEntry.outputs.
//
// `apply_cached_outputs` reads the blobs back and writes them to the new
// --out-dir with the same file names. Returns `bool` so callers can fall
// through to a real rustc invocation when the cache can't restore cleanly.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

/// FIP-0001 keep-A-open #2: the pinned rustc whose `--emit=mir` dialect Flux parses and whose std
/// rlibs the cache is keyed to. This is the operational half of the "contracted frontend" — a single
/// source of truth instead of a magic string. The CI MIR-diff job (.github/workflows/mir-diff.yml)
/// regenerates MIR for a fixed corpus against THIS version and fails the build on any dialect drift,
/// turning the rustc dependency into an enforced contract rather than an implicit assumption.
pub const RUSTC_VERSION: &str = "1.93.1";

/// Where blobs live for a given source-hash key.
///
/// v0.36: rooted in `flux_cache::cache_dir()` — the SAME directory the entry
/// index lives in ($HOME/.flux/cache by default, FLUX_CACHE_DIR to override).
/// Pre-0.36 this was a LITERAL CWD-relative `target/flux-cache` while
/// flux-cache itself walked up from CWD looking for a `target/` dir — two
/// subtly different roots that could disagree (and both were wiped by
/// `rm -rf target`, which is why cold builds never restored).
pub fn blob_dir_for(source_hash: &str) -> PathBuf {
    flux_cache::cache_dir().join("blobs").join(source_hash)
}

/// Extract `--crate-name foo` from rustc args. Returns empty string when
/// missing (rare — cargo always sets it).
fn find_crate_name(args: &[String]) -> String {
    let mut i = 0;
    while i < args.len() {
        if args[i] == "--crate-name" && i + 1 < args.len() {
            return args[i + 1].clone();
        }
        i += 1;
    }
    String::new()
}

/// Extract `--out-dir` from rustc args.
fn find_out_dir(args: &[String]) -> String {
    let mut i = 0;
    while i < args.len() {
        if args[i] == "--out-dir" && i + 1 < args.len() {
            return args[i + 1].clone();
        }
        i += 1;
    }
    String::new()
}

/// Cache T2: the artifact extensions THIS invocation must produce, derived from `--emit`.
/// A `--emit=link` lib pass requires an `.rlib`; a `--emit=metadata` pass requires an `.rmeta`.
/// apply_cached_outputs refuses a cached entry that doesn't cover these (it would otherwise ship a
/// build missing the artifact downstream needs -> "extern location does not exist" rc=101).
fn required_exts(args: &[String]) -> Vec<&'static str> {
    let mut emit = String::new();
    let mut i = 0;
    while i < args.len() {
        if args[i] == "--emit" && i + 1 < args.len() { emit = args[i + 1].clone(); break; }
        if let Some(v) = args[i].strip_prefix("--emit=") { emit = v.to_string(); break; }
        i += 1;
    }
    let kinds: Vec<&str> = emit.split(',').map(|p| p.split('=').next().unwrap_or(p)).collect();
    let mut req = Vec::new();
    if kinds.contains(&"metadata") { req.push("rmeta"); }
    if kinds.contains(&"link") { req.push("rlib"); } // a lib link pass; ext-less bins aren't cached anyway
    req
}

/// Cache T4: the EXTRA artifacts a `--emit=link` pass writes when the unit's crate-type list goes
/// beyond `lib`/`rlib` — a `cdylib`/`dylib` shared object or a `staticlib` archive, named for the
/// target (`lib<crate><extra>.so` on Linux, `.dylib` on Apple, `<crate><extra>.dll` on Windows,
/// `<crate><extra>.wasm` on wasm32). T2 only ever required the `.rlib`, so a hit restored the rlib
/// and never the `.so`: cargo found its output missing (`FailedToReadMetadata { …/libif_watch-
/// <hash>.so }`) and marked the unit dirty on EVERY build. if-watch declares
/// `crate-type = ["cdylib", "lib"]` and sits under libp2p-tcp, so each sigil "no-op" rebuilt
/// if-watch → libp2p → flux-p2p → sigil-api → sigil-node → sigil-top (measured 2026-10-08:
/// 46–64 s and 61–236 s CPU for a build with nothing changed). Proc-macros need no entry here:
/// they never produce an `.rlib`, so T2 already makes them a miss.
fn extra_link_artifacts(args: &[String]) -> Vec<String> {
    let mut emit = String::new();
    let mut types: Vec<String> = Vec::new();
    let mut target = String::new();
    let mut i = 0;
    while i < args.len() {
        let a = &args[i];
        let next = args.get(i + 1);
        if a == "--emit" { if let Some(v) = next { emit = v.clone(); } }
        else if let Some(v) = a.strip_prefix("--emit=") { emit = v.to_string(); }
        else if a == "--crate-type" { if let Some(v) = next { types.push(v.clone()); } }
        else if let Some(v) = a.strip_prefix("--crate-type=") { types.push(v.to_string()); }
        else if a == "--target" { if let Some(v) = next { target = v.clone(); } }
        else if let Some(v) = a.strip_prefix("--target=") { target = v.to_string(); }
        i += 1;
    }
    if !emit.split(',').any(|p| p.split('=').next() == Some("link")) { return Vec::new(); }
    let cn = find_crate_name(args);
    if cn.is_empty() { return Vec::new(); }
    let stem = format!("{}{}", cn, find_extra_filename(args));
    let windows = target.contains("windows");
    let msvc = windows && target.contains("msvc");
    let mut out = Vec::new();
    for t in types.iter().flat_map(|t| t.split(',')) {
        let name = match t {
            "cdylib" | "dylib" if target.starts_with("wasm32") => format!("{stem}.wasm"),
            "cdylib" | "dylib" if windows => format!("{stem}.dll"),
            "cdylib" | "dylib" if target.contains("apple") => format!("lib{stem}.dylib"),
            "cdylib" | "dylib" => format!("lib{stem}.so"),
            "staticlib" if msvc => format!("{stem}.lib"),
            "staticlib" => format!("lib{stem}.a"),
            _ => continue,
        };
        if !out.contains(&name) { out.push(name); }
    }
    out
}

/// Cache T2b: the `-C extra-filename=<suffix>` (e.g. "-361b6c44…") that determines this crate's output
/// filename `lib<crate><suffix>.<ext>`. Cargo passes it as `-C extra-filename=…` or `-Cextra-filename=…`.
fn find_extra_filename(args: &[String]) -> String {
    let mut i = 0;
    while i < args.len() {
        if args[i] == "-C" && i + 1 < args.len() {
            if let Some(v) = args[i + 1].strip_prefix("extra-filename=") { return v.to_string(); }
        }
        if let Some(v) = args[i].strip_prefix("-Cextra-filename=") { return v.to_string(); }
        i += 1;
    }
    String::new()
}

/// (filename, full-path) for each `--extern name=path` whose path is present. The filename is the
/// dep's stable identity (lib<crate>-<metahash>.<ext>); the path is where its rmeta/rlib lives now.
fn extern_dep_paths(args: &[String]) -> Vec<(String, String)> {
    let mut v = Vec::new();
    let mut i = 0;
    while i < args.len() {
        if args[i] == "--extern" && i + 1 < args.len() {
            if let Some((_name, path)) = args[i + 1].split_once('=') {
                if let Some(base) = std::path::Path::new(path).file_name() {
                    v.push((base.to_string_lossy().to_string(), path.to_string()));
                }
            }
        }
        i += 1;
    }
    v
}

/// T2c closure-consistency sidecar: `<cache_dir>/closure/<cache_key>` records the content-hash of
/// every --extern dep the entry was built against, so a restore can verify the CURRENT deps still
/// match. v0.36: rooted in the shared `flux_cache::cache_dir()`, same as the blobs.
fn closure_sidecar_for(cache_key: &str) -> PathBuf {
    flux_cache::cache_dir().join("closure").join(cache_key)
}

/// Recognised emit extensions. The empty string covers static-libs / binaries
/// that rustc emits without an extension (e.g. an `--emit=link` binary).
// Cache T3 (revised): `.d` (dep-info) IS cached, but never raw-restored. The original T3 dropped it
// entirely ("rustc regenerates it for free") — false on the HIT path, where rustc never runs: cargo
// then has no dep-info to encode into .fingerprint/dep-lib-*, logs "fingerprint error", and the unit
// goes StaleItem(MissingFile dep-lib-*) DIRTY on every subsequent build forever (measured 2026-07-21:
// 19 permanently-dirty registry roots cascading into 166 dirty units, sigil "no-op" check = 216s).
// The stale-absolute-path hazard T3 was guarding against is handled at restore time instead:
// restore_dep_info() validates every dep path against THIS invocation and rewrites the volatile
// target side; anything unverifiable is a MISS, never a guess.
const CACHEABLE_EXTS: &[&str] = &["rmeta", "rlib"];

/// Cache T3-fix: where THIS invocation's dep-info (.d) lands — `Some(path)` when `--emit` includes
/// dep-info (every real cargo unit does). An explicit `dep-info=<path>` wins; otherwise rustc's
/// default `<out_dir>/<crate_name><extra-filename>.d`.
fn dep_info_dest(args: &[String]) -> Option<PathBuf> {
    let mut emit = String::new();
    let mut i = 0;
    while i < args.len() {
        if args[i] == "--emit" && i + 1 < args.len() { emit = args[i + 1].clone(); break; }
        if let Some(v) = args[i].strip_prefix("--emit=") { emit = v.to_string(); break; }
        i += 1;
    }
    for part in emit.split(',') {
        let mut it = part.splitn(2, '=');
        if it.next() != Some("dep-info") { continue; }
        if let Some(p) = it.next() { return Some(PathBuf::from(p)); }
        let out_dir = find_out_dir(args);
        let cn = find_crate_name(args);
        if out_dir.is_empty() || cn.is_empty() { return None; }
        return Some(PathBuf::from(out_dir).join(format!("{}{}.d", cn, find_extra_filename(args))));
    }
    None
}

/// Split the RHS of a makefile dep line on unescaped spaces (rustc escapes embedded spaces as `\ `).
fn split_dep_paths(rhs: &str) -> Vec<String> {
    let mut v = Vec::new();
    let mut cur = String::new();
    let mut chars = rhs.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\\' if chars.peek() == Some(&' ') => { cur.push(' '); chars.next(); }
            ' ' => { if !cur.is_empty() { v.push(std::mem::take(&mut cur)); } }
            _ => cur.push(c),
        }
    }
    if !cur.is_empty() { v.push(cur); }
    v
}

/// Cache T5: does every `# env-dep:` line of a stored dep-info hold in this process's env?
/// rustc writes `# env-dep:NAME=VALUE` for a variable it read set and `# env-dep:NAME` for one
/// it found unset, escaping `\\`, `\n` and `\r` in VALUE. An unreadable blob is a miss.
/// `OUT_DIR` is exempt: its value is the producing target dir's own build path by design
/// (cross-target-dir hits depend on it), and what it points at is a dep file, not a string:
/// its content is checked by the T6 gate below.
fn env_deps_match(d_path: &Path) -> bool {
    let Ok(raw) = fs::read_to_string(d_path) else { return false };
    raw.lines().filter_map(|l| l.strip_prefix("# env-dep:")).all(|dep| {
        let (name, want) = match dep.split_once('=') {
            Some((n, v)) => (n, Some(unescape_env_dep(v))),
            None => (dep, None),
        };
        name == "OUT_DIR" || std::env::var(name).ok() == want
    })
}

/// T6 sidecar: `<cache_dir>/inputs/<cache_key>` holds `<blake3> <path>` for every file rustc read
/// that the cache key does not cover.
fn inputs_sidecar_for(cache_key: &str) -> PathBuf {
    flux_cache::cache_dir().join("inputs").join(cache_key)
}

/// Cache T6 (2026-11-05, found while testing a Quillon fix): the key covers the root source file and
/// every `.rs` under the root's directory. rustc also reads files the key cannot see: assets through
/// `include_str!` / `include_bytes!`, modules through `#[path]` or `include!` from another directory,
/// generated code in OUT_DIR. Editing one left the key unchanged, so a library crate was restored from
/// the OLD compile: a clean build carrying stale content. This lists those files from the dep-info.
/// Mirrors `module_tree_digest`: a path going through `..`, or through a `target` or hidden directory,
/// is outside what that digest walks.
fn unkeyed_inputs(dep_info: &str, src_file: &str) -> Vec<String> {
    use std::path::Component;
    let tree = Path::new(src_file).parent();
    let mut inputs = Vec::new();
    for line in dep_info.lines() {
        if line.starts_with('#') { continue; }
        let Some((_, rhs)) = line.split_once(": ") else { continue };
        for dep in split_dep_paths(rhs) {
            let path = Path::new(&dep);
            let walked = path.extension().map_or(false, |e| e == "rs")
                && tree.map_or(false, |t| path.starts_with(t))
                && path.components().all(|c| match c {
                    Component::ParentDir => false,
                    Component::Normal(n) => {
                        let n = n.to_string_lossy();
                        n != "target" && !n.starts_with('.')
                    }
                    _ => true,
                });
            if !walked && !inputs.contains(&dep) { inputs.push(dep); }
        }
    }
    inputs
}

/// T6 store side: record the content of every unkeyed input next to the entry.
fn record_unkeyed_inputs(cache_key: &str, dep_info_path: &Path, src_file: &str) {
    let Ok(dep_info) = fs::read_to_string(dep_info_path) else { return };
    let mut lines = String::new();
    for dep in unkeyed_inputs(&dep_info, src_file) {
        if let Some(hash) = flux_cache::hash_file(&dep) {
            lines.push_str(&format!("{hash} {dep}\n"));
        }
    }
    let side = inputs_sidecar_for(cache_key);
    if let Some(parent) = side.parent() { fs::create_dir_all(parent).ok(); }
    fs::write(&side, lines).ok();
}

/// T6 restore side: do all unkeyed inputs of a stored dep-info still have the content they had at
/// compile time? A unit with none needs no sidecar, so existing entries for ordinary crates stay valid.
/// A unit with some and no sidecar was stored before T6: unverifiable, so a miss, never a guess.
fn unkeyed_inputs_match(stored_dep_info: &Path, src_file: &str, cache_key: &str) -> bool {
    let Ok(dep_info) = fs::read_to_string(stored_dep_info) else { return false };
    let inputs = unkeyed_inputs(&dep_info, src_file);
    if inputs.is_empty() { return true; }
    let Ok(recorded) = fs::read_to_string(inputs_sidecar_for(cache_key)) else { return false };
    let want: std::collections::HashMap<&str, &str> = recorded
        .lines()
        .filter_map(|l| l.split_once(' '))
        .map(|(hash, dep)| (dep, hash))
        .collect();
    inputs.iter().all(|dep| match (want.get(dep.as_str()), flux_cache::hash_file(dep)) {
        (Some(expected), Some(now)) => *expected == now,
        _ => false,
    })
}

/// T7 sidecar: `<cache_dir>/native/<cache_key>` holds one digest over every native library this unit could link in.
fn native_sidecar_for(cache_key: &str) -> PathBuf {
    flux_cache::cache_dir().join("native").join(cache_key)
}

/// The directories rustc searches for native libraries: `-L native=DIR`, `-L all=DIR` and a bare `-L DIR`.
/// `dependency` and `crate` hold Rust crates, which `--extern` and the closure sidecar already pin.
fn native_search_dirs(args: &[String]) -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = Vec::new();
    let mut i = 0;
    while i < args.len() {
        let spec = if args[i] == "-L" { i += 1; args.get(i).map(|s| s.as_str()) } else { args[i].strip_prefix("-L").filter(|v| !v.is_empty()) };
        i += 1;
        let Some(spec) = spec else { continue };
        let dir = match spec.split_once('=') {
            Some(("dependency" | "crate", _)) => continue,
            Some(("native" | "all" | "framework", d)) => d,
            _ => spec,
        };
        let dir = PathBuf::from(dir);
        if !dirs.contains(&dir) { dirs.push(dir); }
    }
    dirs
}

/// Content of a static archive without the parts `ar` fills in anew on every run (date, owner, mode), so a library that
/// a build script makes again from the same C code counts as the same. Anything that is not a plain archive: all bytes.
fn native_file_digest(path: &Path) -> Option<String> {
    let bytes = fs::read(path).ok()?;
    let mut h = flux_cache::blake3::Hasher::new();
    const MAGIC: &[u8] = b"!<arch>\n";
    let mut pos = MAGIC.len();
    if !bytes.starts_with(MAGIC) {
        h.update(&bytes);
        return Some(h.finalize().to_hex().to_string());
    }
    while pos < bytes.len() {
        // 60-byte header: name 16, date 12, uid 6, gid 6, mode 8, size 10, end mark 2
        let head = bytes.get(pos..pos + 60);
        let size = head.filter(|x| &x[58..60] == b"`\n")
            .and_then(|x| std::str::from_utf8(&x[48..58]).ok())
            .and_then(|x| x.trim().parse::<usize>().ok());
        let body = size.and_then(|n| bytes.get(pos + 60..(pos + 60).checked_add(n)?));
        let (Some(head), Some(body)) = (head, body) else {
            // not laid out the way we read it: take every byte, never a guess
            let mut all = flux_cache::blake3::Hasher::new();
            all.update(&bytes);
            return Some(all.finalize().to_hex().to_string());
        };
        h.update(&head[..16]);
        h.update(&(body.len() as u64).to_le_bytes());
        h.update(body);
        pos += 60 + body.len() + body.len() % 2;
    }
    Some(h.finalize().to_hex().to_string())
}

/// Reading a large library again for each of the many crates above it would be slow, so its digest is kept under the
/// file's identity: path, inode, size, and both change times to the nanosecond.
fn native_file_digest_remembered(path: &Path) -> Option<String> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let m = fs::metadata(path).ok()?;
        if m.len() < 4 * 1024 * 1024 { return native_file_digest(path); }
        let id = format!("{}|{}|{}|{}|{}.{}|{}.{}", path.display(), m.dev(), m.ino(), m.len(), m.mtime(), m.mtime_nsec(), m.ctime(), m.ctime_nsec());
        let memo = flux_cache::cache_dir().join("native-files").join(flux_cache::blake3::hash(id.as_bytes()).to_hex().to_string());
        if let Ok(d) = fs::read_to_string(&memo) { if d.len() == 64 { return Some(d); } }
        let d = native_file_digest(path)?;
        if let Some(parent) = memo.parent() { fs::create_dir_all(parent).ok(); }
        let tmp = memo.with_extension(format!("tmp.{}", std::process::id()));
        if fs::write(&tmp, &d).is_ok() { let _ = fs::rename(&tmp, &memo); }
        Some(d)
    }
    #[cfg(not(unix))]
    { native_file_digest(path) }
}

/// Which native search directories can put code INTO this unit's `.rlib`. rustc packs a static native library into the
/// crate that asks for it, never into the crates above it. A unit asks with `-l` (from its build script) or with a
/// `#[link]` line in its source; the second cannot be seen here, so every directory under the unit's own build-script
/// folder counts too. The crates above get the same `-L` flags only so the last link can find the files: they are left
/// alone, and are built again anyway when the library below them comes out different.
fn native_dirs_to_check(args: &[String], own_out_dir: Option<&Path>) -> Vec<PathBuf> {
    let asks = args.iter().any(|a| a == "-l" || (a.starts_with("-l") && !a.starts_with("--")));
    native_search_dirs(args).into_iter()
        .filter(|d| asks || own_out_dir.map_or(false, |o| d.starts_with(o)))
        .collect()
}

/// Cache T7 (2026-12-21, found by the truth test): a crate can carry C code. Its build script makes `libfoo.a`, and rustc
/// packs that library into the `.rlib`. rustc never lists it in the dep-info and the key drops `-L`, so when only the C
/// code changed, the old `.rlib` came back with the old C code in it. One digest over every library file this unit can
/// pack in; `None` when there is none to look at. The directory's own path is left out, so a project built in another
/// folder still matches. A directory with very many libraries (a system one) is compared by name, size and date instead
/// of by content.
fn native_libs_digest(args: &[String]) -> Option<String> {
    let own = std::env::var_os("OUT_DIR").map(PathBuf::from);
    let dirs = native_dirs_to_check(args, own.as_deref());
    if dirs.is_empty() { return None; }
    let mut h = flux_cache::blake3::Hasher::new();
    for dir in &dirs {
        h.update(b"dir\0");
        let Ok(entries) = fs::read_dir(dir) else { h.update(b"unreadable"); continue };
        let mut files: Vec<(String, PathBuf)> = entries.flatten()
            .map(|e| (e.file_name().to_string_lossy().to_string(), e.path()))
            .filter(|(n, _)| {
                n.contains(".so.") || matches!(Path::new(n).extension().and_then(|e| e.to_str()),
                    Some("a" | "lib" | "o" | "obj" | "so" | "dylib" | "tbd" | "dll"))
            })
            .collect();
        files.sort();
        let many = files.len() > 200;
        for (name, path) in files {
            let what = if many {
                let m = fs::metadata(&path).ok();
                let t = m.as_ref().and_then(|m| m.modified().ok()).and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok());
                format!("{:?} {:?}", m.map(|m| m.len()), t)
            } else {
                native_file_digest_remembered(&path).unwrap_or_else(|| "unreadable".into())
            };
            h.update(name.as_bytes());
            h.update(b"\0");
            h.update(what.as_bytes());
            h.update(b"\0");
        }
    }
    Some(h.finalize().to_hex().to_string())
}

/// Inverse of rustc's `escape_dep_env` (`\\` → `\`, `\n` → newline, `\r` → CR).
fn unescape_env_dep(v: &str) -> String {
    let mut out = String::with_capacity(v.len());
    let mut it = v.chars();
    while let Some(c) = it.next() {
        if c != '\\' { out.push(c); continue; }
        match it.next() {
            Some('n') => out.push('\n'),
            Some('r') => out.push('\r'),
            Some(o) => out.push(o),
            None => out.push('\\'),
        }
    }
    out
}

/// Cache T3-fix: validated dep-info restore. The stored .d's TARGET side embeds the PRODUCING
/// build's out-dir (volatile) and its DEP side lists the source files the unit was compiled from.
/// Parse the blob; REQUIRE the current positional .rs source among the deps and every dep path to
/// exist on this filesystem (a cross-workspace path mismatch is a MISS, never a guess — the exact
/// hazard the original T3 removal was about); then rewrite the target side to THIS invocation's
/// out-dir and write atomically. Preserves `# env-dep:` lines verbatim (cargo fingerprints env-var
/// deps from them).
fn restore_dep_info(blob_dir: &Path, stored: &str, dest: &Path, rustc_args: &[String], out_dir: &Path) -> bool {
    let Ok(raw) = fs::read_to_string(blob_dir.join(stored)) else { return false };
    let src_file = rustc_args.iter()
        .find(|a| a.ends_with(".rs") && !a.starts_with("--"))
        .cloned().unwrap_or_default();
    let mut deps: Vec<String> = Vec::new();
    let mut env_lines: Vec<&str> = Vec::new();
    for line in raw.lines() {
        if line.starts_with('#') {
            if line.starts_with("# env-dep:") { env_lines.push(line); }
            continue;
        }
        let Some((_, rhs)) = line.split_once(": ") else { continue };
        for p in split_dep_paths(rhs) {
            if !deps.contains(&p) { deps.push(p); }
        }
    }
    if deps.is_empty() { return false; }
    if !src_file.is_empty() && !deps.iter().any(|d| d == &src_file) { return false; }
    for d in &deps {
        if !Path::new(d).exists() { return false; }
    }
    let cn = find_crate_name(rustc_args);
    let extra = find_extra_filename(rustc_args);
    let dep_list = deps.iter().map(|d| d.replace(' ', "\\ ")).collect::<Vec<_>>().join(" ");
    let mut out = String::new();
    for ext in CACHEABLE_EXTS {
        let f = out_dir.join(format!("lib{}{}.{}", cn, extra, ext));
        if f.exists() { out.push_str(&format!("{}: {}\n", f.display(), dep_list)); }
    }
    out.push_str(&format!("{}: {}\n", dest.display(), dep_list));
    out.push('\n');
    for d in &deps { out.push_str(&format!("{}:\n", d.replace(' ', "\\ "))); }
    if !env_lines.is_empty() {
        out.push('\n');
        for l in env_lines { out.push_str(l); out.push('\n'); }
    }
    let tmp = dest.with_extension(format!("d.tmp.{}", std::process::id()));
    if fs::write(&tmp, out).is_err() { let _ = fs::remove_file(&tmp); return false; }
    match fs::rename(&tmp, dest) {
        Ok(()) => true,
        Err(_) => { let _ = fs::remove_file(&tmp); false }
    }
}

/// Scan `out_dir` for files belonging to this crate's compilation and return
/// the matching file names (without the directory prefix). Recognised by
/// containing `crate_name` as a substring and having a known extension.
/// rustc generates names like `lib<crate>-<metadata-hash>.<ext>`; the hash
/// is deterministic for a given (args, source) so the SAME compilation
/// re-run will land on the same file name — which is exactly what makes
/// the side-blob cache work.
// SUPERSEDED by exact-filename collection in collect_outputs: this crate_name-substring scan grabbed
// EVERY metahash-variant of a crate in the shared out_dir, polluting entries (the 223-reject bug). Kept
// only for the unit test that documents the old behavior; not used in production.
#[allow(dead_code)]
fn scan_outputs(out_dir: &Path, crate_name: &str) -> Vec<String> {
    let mut found = Vec::new();
    let Ok(entries) = fs::read_dir(out_dir) else { return found; };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        if !name.contains(crate_name) { continue; }
        // Quickly filter by recognised extension.
        if let Some(dot) = name.rfind('.') {
            let ext = &name[dot + 1..];
            if !CACHEABLE_EXTS.contains(&ext) {
                continue;
            }
        } else {
            // No extension — could be a binary. Skip for safety.
            continue;
        }
        found.push(name);
    }
    found
}

/// Side-blob a single output file. Returns the file name on success.
/// v0.36: reports the copied bytes to flux-cache's running disk total so the
/// FLUX_CACHE_DISK_CAP eviction sees blob growth (blobs are the bulk of the
/// cache by bytes; the index entries alone are ~KiB).
fn copy_output_to_blob(out_dir: &Path, blob_dir: &Path, file_name: &str) -> Option<String> {
    let src = out_dir.join(file_name);
    let dst = blob_dir.join(file_name);
    fs::create_dir_all(blob_dir).ok()?;
    let bytes = fs::copy(&src, &dst).ok()?;
    flux_cache::add_external_bytes(bytes);
    Some(file_name.to_string())
}

/// Restore a single output file from the blob dir. Returns true if the
/// file was successfully written to out_dir.
fn restore_output_from_blob(blob_dir: &Path, out_dir: &Path, file_name: &str) -> bool {
    let src = blob_dir.join(file_name);
    let dst = out_dir.join(file_name);
    if !src.exists() { return false; }
    if let Some(parent) = dst.parent() {
        fs::create_dir_all(parent).ok();
    }
    // ATOMIC restore (the "unknown file type" / residual-ICE fix): copy to a per-process temp then
    // rename. fs::copy alone is NOT atomic — under cargo's parallelism two restores of the same output
    // path (a crate compiled in two feature-unifications shares one filename) or a restore racing a
    // concurrent rustc/linker read leave a HALF-written file -> `mold: unknown file type` / a torn
    // rmeta -> ICE. rename(2) within the same dir is atomic: a reader sees either the old complete file
    // or the new complete one, never a torn one.
    let tmp = out_dir.join(format!(".{}.tmp.{}", file_name, std::process::id()));
    if fs::copy(&src, &tmp).is_err() {
        let _ = fs::remove_file(&tmp);
        return false;
    }
    match fs::rename(&tmp, &dst) {
        Ok(()) => true,
        Err(_) => { let _ = fs::remove_file(&tmp); false }
    }
}

/// Collect outputs from a successful rustc invocation, side-blob the file
/// contents, and return a CacheEntry pointing at the blob file names.
///
/// MUST be called AFTER rustc has run successfully (the function reads the
/// files rustc just emitted).
pub fn collect_outputs(rustc_args: &[String], cache_key: &str) -> flux_cache::CacheEntry {
    let raw_args: Vec<String> = rustc_args.to_vec();

    // Find source file (positional .rs arg).
    let source_file = rustc_args.iter()
        .find(|a| a.ends_with(".rs") && !a.starts_with("--"))
        .cloned()
        .unwrap_or_default();

    let crate_name = find_crate_name(&raw_args);
    let out_dir = find_out_dir(&raw_args);

    let mut outputs = HashMap::new();

    if !source_file.is_empty() && !crate_name.is_empty() && !out_dir.is_empty() {
        // 0.33: key blobs on the wrapper's STABLE normalized cache_key (same key the
        // entry is stored/looked-up under), not a raw-args hash that embeds absolute
        // --extern/-L/--out-dir paths. The raw-args fallback fires only for keyless
        // direct callers (the unit tests). This is the fix that makes apply_cached_
        // outputs actually find its blobs (was 0% effective over 753 builds).
        let source_hash = if !cache_key.is_empty() {
            cache_key.to_string()
        } else {
            flux_cache::compute_hash(Some(&source_file), &raw_args)
        };
        if !source_hash.is_empty() {
            let blob_dir = blob_dir_for(&source_hash);
            let out_dir_path = PathBuf::from(&out_dir);
            // Collect the EXACT artifact(s) THIS invocation produced — lib<crate><extra-filename>.<ext>
            // — NOT a crate_name substring scan. The substring scan grabbed EVERY metahash-variant of a
            // crate present in the shared out_dir (we measured one entry's blobdir holding 5 distinct
            // libhashbrown-*.{rmeta,rlib} variants), so outputs[ext] held an ARBITRARY/wrong variant (or
            // no rlib) -> a later link-pass lookup hit an entry whose rlib was the wrong variant or
            // absent -> T2 reject. That was the bulk of the 223 wrongly-rejected hits. Exact-name
            // collection (crate-name + -C extra-filename) stores only this pass's own artifacts.
            let extra = find_extra_filename(&raw_args);
            for ext in ["rmeta", "rlib"] {
                let fname = format!("lib{}{}.{}", crate_name, extra, ext);
                if out_dir_path.join(&fname).exists() {
                    if let Some(stored) = copy_output_to_blob(&out_dir_path, &blob_dir, &fname) {
                        outputs.insert(ext.to_string(), stored);
                    }
                }
            }
            // Cache T4: the shared object / static archive a cdylib|dylib|staticlib unit also
            // wrote, plus a Windows import library beside a .dll when rustc made one. Keyed
            // `x:<file name>` so apply can demand exactly the files this invocation expects.
            if !outputs.is_empty() {
                let mut extras = extra_link_artifacts(&raw_args);
                for dll in extras.clone().iter().filter(|n| n.ends_with(".dll")) {
                    extras.push(format!("{dll}.lib"));
                    extras.push(format!("lib{dll}.a"));
                }
                for fname in extras {
                    if out_dir_path.join(&fname).exists() {
                        if let Some(stored) = copy_output_to_blob(&out_dir_path, &blob_dir, &fname) {
                            outputs.insert(format!("x:{fname}"), stored);
                        }
                    }
                }
            }
            // Cache T3-fix: ALSO capture the dep-info (.d) rustc just wrote. Without it a later
            // cache HIT skips rustc, cargo never gets dep-info to encode into .fingerprint/
            // dep-lib-*, and the unit is dirty on every subsequent build forever. Restore is
            // validated + path-rewritten (restore_dep_info), so the original T3 stale-path
            // hazard stays fixed.
            if !outputs.is_empty() {
                if let Some(d_path) = dep_info_dest(&raw_args) {
                    if d_path.exists() {
                        if let (Some(dir), Some(name)) = (
                            d_path.parent(),
                            d_path.file_name().map(|n| n.to_string_lossy().to_string()),
                        ) {
                            if let Some(stored) = copy_output_to_blob(dir, &blob_dir, &name) {
                                outputs.insert("d".to_string(), stored);
                            }
                        }
                    }
                }
            }
        }
    }

    // entry.source_hash is what apply_cached_outputs uses to reconstruct the blob
    // dir on a hit — it MUST equal the key the blobs were written under (cache_key).
    let source_hash = if !cache_key.is_empty() {
        cache_key.to_string()
    } else if !source_file.is_empty() {
        flux_cache::compute_hash(Some(&source_file), &raw_args)
    } else {
        String::new()
    };

    // T2c: record the content-hash of every --extern dep this unit was built against. A future restore
    // verifies the CURRENT deps still match these — so a dep recompiled with different bytes (same
    // deterministic filename, non-deterministic rmeta content) forces a recompile instead of an ICE.
    if !source_hash.is_empty() && !outputs.is_empty() {
        let mut lines = String::new();
        for (base, path) in extern_dep_paths(&raw_args) {
            if let Some(h) = flux_cache::hash_file(&path) {
                lines.push_str(&format!("{} {}\n", base, h));
            }
        }
        let side = closure_sidecar_for(&source_hash);
        if let Some(parent) = side.parent() { fs::create_dir_all(parent).ok(); }
        fs::write(&side, lines).ok();
    }

    // T7: remember which native libraries this unit could have packed in.
    if !source_hash.is_empty() && !outputs.is_empty() {
        if let Some(digest) = native_libs_digest(&raw_args) {
            let side = native_sidecar_for(&source_hash);
            if let Some(parent) = side.parent() { fs::create_dir_all(parent).ok(); }
            fs::write(&side, digest).ok();
        }
    }

    // T6: remember the content of what rustc read outside the key's reach. Same dep-info as the blob.
    if !source_hash.is_empty() && outputs.contains_key("d") {
        if let Some(d_path) = dep_info_dest(&raw_args) {
            record_unkeyed_inputs(&source_hash, &d_path, &source_file);
        }
    }

    flux_cache::CacheEntry {
        source_hash: source_hash.clone(),
        args_hash: source_hash,
        outputs,
        rustc_version: RUSTC_VERSION.into(),
        timestamp: std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs(),
    }
}

/// Restore cached outputs into the rustc-expected out_dir. Returns `true`
/// when every file in `entry.outputs` restored successfully (cache hit
/// can safely skip rustc); `false` otherwise (caller falls through to
/// running rustc for real).
pub fn apply_cached_outputs(entry: &flux_cache::CacheEntry, rustc_args: &[String]) -> bool {
    if entry.outputs.is_empty() || entry.source_hash.is_empty() {
        return false;
    }
    // T2 required-ext guard: a cache hit MUST carry every artifact this --emit produces (an rlib for
    // a link pass, an rmeta for a metadata pass). A metadata-only entry served to a link pass would
    // skip rustc and leave no .rlib -> downstream "extern location does not exist" rc=101. Refuse it;
    // the wrapper then runs real rustc. (entry.outputs is keyed by extension.)
    for ext in required_exts(rustc_args) {
        if !entry.outputs.contains_key(ext) { return false; }
    }
    // Cache T4 gate: a cdylib/dylib/staticlib link pass also needs its .so/.dll/.a. An entry
    // stored before T4 carries only the rlib — MISS once, and real rustc re-stores it complete.
    let extras = extra_link_artifacts(rustc_args);
    if extras.iter().any(|n| !entry.outputs.contains_key(&format!("x:{n}"))) { return false; }
    // Cache T3-fix gate: when this invocation emits dep-info (every real cargo unit does), a hit
    // MUST also restore a .d — a restore without one leaves the fingerprint permanently incomplete
    // (dep-lib-* never written -> unit dirty on every future build; the sigil 216s "no-op" bug).
    // Entries stored before this fix carry no "d" blob: MISS once, real rustc re-stores complete.
    let dep_dest = dep_info_dest(rustc_args);
    if dep_dest.is_some() && !entry.outputs.contains_key("d") { return false; }
    // T2c closure-consistency guard (the partial-hit ICE fix): a restored crate's rmeta embeds
    // references to the EXACT deps it was compiled against. Filename-identity keys match on a dep's
    // stable filename, but its rmeta CONTENT can still differ (rustc is non-deterministic), so a dep
    // that was a cache MISS (recompiled fresh) leaves this crate's restored rmeta inconsistent ->
    // SIGBUS / "no resolution for an import". Verify every current --extern dep is byte-identical to
    // what the entry was cached against (recorded in the closure sidecar); any mismatch -> miss, so we
    // recompile THIS crate to match its actual deps. Makes a partial hit safe.
    //
    // The sidecar is REQUIRED whenever the unit has extern deps: restore is on by
    // default now, so the old skip-for-legacy-entries would restore pre-sidecar
    // entries UNVERIFIED — the historical SIGBUS / "no resolution for an import"
    // ICE class. An unverifiable closure is a MISS (one recompile, repopulates
    // with a sidecar), never a restore. Dep-less units (no --extern) are vacuously
    // consistent and need no sidecar.
    let externs = extern_dep_paths(rustc_args);
    if !externs.is_empty() {
        match std::fs::read_to_string(closure_sidecar_for(&entry.source_hash)) {
            Ok(recorded) => {
                let want: std::collections::HashMap<&str, &str> =
                    recorded.lines().filter_map(|l| l.split_once(' ')).collect();
                for (base, path) in externs {
                    match want.get(base.as_str()) {
                        Some(&expected) => {
                            if flux_cache::hash_file(&path).as_deref() != Some(expected) {
                                return false; // a dep changed since cache time -> recompile this crate
                            }
                        }
                        // A dep the sidecar never recorded is just as unverifiable
                        // as a missing sidecar: miss, don't guess.
                        None => return false,
                    }
                }
            }
            Err(_) => return false, // no sidecar + has deps -> unverifiable -> miss
        }
    }
    // Cache T5 env-dep gate (2026-10-19, the sigil-r3 incident): the key covers source + flags,
    // NOT the values a crate reads through env!()/option_env!() — rustc records those in the
    // dep-info as `# env-dep:NAME=VALUE`. A SIGIL_NETWORK=sigil-r3 build restored the sigil-g2
    // compile of sigil-header (same source, same flags, a different `env!("SIGIL_NET_ID")`) and
    // the "r3" node came up as g2. Every recorded env-dep must hold in THIS invocation's
    // environment before anything is restored, or it is a miss. Checked before the first file
    // is written, so a refused entry leaves the out-dir untouched.
    let blob_dir = blob_dir_for(&entry.source_hash);
    if let Some(stored_d) = entry.outputs.get("d") {
        if !env_deps_match(&blob_dir.join(stored_d)) { return false; }
        // Cache T6: same position and same promise for files. See `unkeyed_inputs`.
        let src_file = rustc_args.iter()
            .find(|a| a.ends_with(".rs") && !a.starts_with("--"))
            .map(|s| s.as_str())
            .unwrap_or("");
        if !unkeyed_inputs_match(&blob_dir.join(stored_d), src_file, &entry.source_hash) { return false; }
    }
    // Cache T7: the native libraries must be the ones this entry was built with. Stored before T7 = cannot be checked = miss.
    if let Some(now) = native_libs_digest(rustc_args) {
        if fs::read_to_string(native_sidecar_for(&entry.source_hash)).ok().as_deref() != Some(now.as_str()) { return false; }
    }
    let out_dir = find_out_dir(rustc_args);
    if out_dir.is_empty() { return false; }
    if !blob_dir.exists() { return false; }
    let out_dir_path = PathBuf::from(&out_dir);
    for (ext, file_name) in &entry.outputs {
        if ext == "d" { continue; } // dep-info is validated + rewritten below, never raw-restored
        if !restore_output_from_blob(&blob_dir, &out_dir_path, file_name) {
            return false;
        }
    }
    // T2b post-restore NAME guard (the real rc=101 fix): verify the EXACT artifact this invocation
    // expects — lib<crate><extra-filename>.<ext> — now exists. The cache is content-keyed, but a hit
    // can restore a DIFFERENT metadata-hash variant of a multi-feature external dep (we saw libc as
    // both -361b6c44 and -cf571322); the restored .rmeta then carries the wrong embedded hash + name,
    // so a consumer's `--extern <dep>=lib<dep>-<expected>.rmeta` can't find it -> rc=101. If the exact
    // expected file isn't present after restore, treat it as a MISS and run real rustc.
    let cn = find_crate_name(rustc_args);
    let extra = find_extra_filename(rustc_args);
    if !cn.is_empty() {
        for ext in required_exts(rustc_args) {
            if !out_dir_path.join(format!("lib{}{}.{}", cn, extra, ext)).exists() {
                return false;
            }
        }
    }
    if extras.iter().any(|n| !out_dir_path.join(n).exists()) { return false; }
    // Cache T3-fix: materialize the dep-info LAST, once the hit is otherwise definitive, so cargo
    // can encode a complete fingerprint (dep-lib-*) exactly as if rustc had run. Validation failure
    // (foreign paths, missing sources) is a MISS — real rustc then rewrites everything it touched.
    if let (Some(dest), Some(stored)) = (dep_dest, entry.outputs.get("d")) {
        if !restore_dep_info(&blob_dir, stored, &dest, rustc_args, &out_dir_path) { return false; }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::SystemTime;

    // Tests below mutate the process-global CWD (source paths are relative in some fixtures);
    // serialize them so cargo's parallel runner (what a `fluxc combo` invokes) can't race them.
    // Poison-tolerant.
    static CWD_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    fn cwd_guard() -> std::sync::MutexGuard<'static, ()> {
        CWD_LOCK.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// v0.36: blob/closure paths now root in `flux_cache::cache_dir()` — by
    /// default the user's REAL shared cache ($HOME/.flux/cache). Pin an
    /// isolated per-process dir before any cache-touching test so tests never
    /// write into (or evict) the real cache. OnceLock semantics: the first
    /// call wins for the whole test binary.
    fn iso() {
        let _ = flux_cache::set_cache_dir(
            std::env::temp_dir().join(format!("flux-driver-test-{}", std::process::id())),
        );
    }

    fn tmp_dir(name: &str) -> PathBuf {
        let t = std::env::temp_dir().join(format!("flux-driver-test-{}-{}", name, SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
        fs::create_dir_all(&t).unwrap();
        t
    }

    #[test]
    fn find_crate_name_and_out_dir() {
        let args: Vec<String> = vec![
            "--crate-name".into(), "mycrate".into(),
            "--out-dir".into(), "/tmp/flux-test".into(),
            "src/lib.rs".into(),
        ];
        assert_eq!(find_crate_name(&args), "mycrate");
        assert_eq!(find_out_dir(&args), "/tmp/flux-test");
    }

    #[test]
    fn scan_outputs_finds_crate_files() {
        let dir = tmp_dir("scan");
        fs::write(dir.join("libfoo-abc123.rmeta"), b"r").unwrap();
        fs::write(dir.join("libfoo-abc123.rlib"), b"l").unwrap();
        fs::write(dir.join("foo-abc123.d"), b"d").unwrap();      // T3: .d is no longer cached
        fs::write(dir.join("libbar-xyz.rmeta"), b"x").unwrap();   // wrong crate
        fs::write(dir.join("libfoo-abc123.so"), b"so").unwrap();  // unsupported ext
        let found = scan_outputs(&dir, "foo");
        assert_eq!(found.len(), 2, "T3: only rmeta+rlib, NOT .d — got {found:?}");
        assert!(found.iter().any(|f| f == "libfoo-abc123.rmeta"));
        assert!(found.iter().any(|f| f == "libfoo-abc123.rlib"));
        assert!(!found.iter().any(|f| f == "foo-abc123.d"), "T3: .d must NOT be collected");
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn collect_then_apply_roundtrip() {
        iso();
        let _cwd = cwd_guard();
        // We can't run rustc in unit tests — simulate by:
        // 1. pre-populating an `out_dir` with fake "outputs"
        // 2. calling collect_outputs (which side-blobs them)
        // 3. clearing out_dir
        // 4. calling apply_cached_outputs and asserting the files come back

        let workspace = tmp_dir("roundtrip");
        let out_dir = workspace.join("out");
        fs::create_dir_all(&out_dir).unwrap();
        let src_file = workspace.join("src").join("lib.rs");
        fs::create_dir_all(src_file.parent().unwrap()).unwrap();
        fs::write(&src_file, b"// hello").unwrap();
        let rmeta_content = b"fake rmeta bytes";
        let rlib_content = b"fake rlib bytes longer content here";
        fs::write(out_dir.join("libdemo-deadbeef.rmeta"), rmeta_content).unwrap();
        fs::write(out_dir.join("libdemo-deadbeef.rlib"), rlib_content).unwrap();

        // CWD change kept for path-relativity realism; blobs land in the iso() cache dir now.
        let orig_cwd = std::env::current_dir().unwrap();
        std::env::set_current_dir(&workspace).unwrap();

        let args: Vec<String> = vec![
            "--crate-name".into(), "demo".into(),
            "-C".into(), "extra-filename=-deadbeef".into(),
            "--out-dir".into(), out_dir.to_string_lossy().to_string(),
            src_file.to_string_lossy().to_string(),
        ];

        let key = flux_cache::compute_hash(Some(&src_file.to_string_lossy()), &args);
        let entry = collect_outputs(&args, &key);
        assert!(!entry.source_hash.is_empty(), "entry has no source_hash");
        assert_eq!(entry.source_hash, key, "0.33: entry.source_hash must equal the cache_key");
        assert_eq!(entry.outputs.len(), 2, "expected 2 outputs, got {:?}", entry.outputs);

        // Clear the out_dir to prove apply actually restores.
        fs::remove_dir_all(&out_dir).unwrap();
        fs::create_dir_all(&out_dir).unwrap();
        assert!(!out_dir.join("libdemo-deadbeef.rmeta").exists());

        let applied = apply_cached_outputs(&entry, &args);
        assert!(applied, "apply_cached_outputs returned false");
        assert_eq!(fs::read(out_dir.join("libdemo-deadbeef.rmeta")).unwrap(), rmeta_content);
        assert_eq!(fs::read(out_dir.join("libdemo-deadbeef.rlib")).unwrap(), rlib_content);

        std::env::set_current_dir(&orig_cwd).unwrap();
        fs::remove_dir_all(&workspace).ok();
    }

    /// T3-fix: a dep-info-emitting unit round-trips its .d through the cache — collect stores it,
    /// apply validates + rewrites it into THIS out-dir so cargo can persist a complete fingerprint.
    #[test]
    fn dep_info_roundtrip() {
        iso();
        let _cwd = cwd_guard();
        // T5: the recorded env-dep must hold in this process for the hit to apply.
        std::env::set_var("FLUX_T5_ROUNDTRIP", "demo");
        let workspace = tmp_dir("depinfo");
        let out_dir = workspace.join("out");
        fs::create_dir_all(&out_dir).unwrap();
        let src_file = workspace.join("src").join("lib.rs");
        fs::create_dir_all(src_file.parent().unwrap()).unwrap();
        fs::write(&src_file, b"// depinfo").unwrap();
        let src_str = src_file.to_string_lossy().to_string();
        fs::write(out_dir.join("libdemo-d1d1d1.rmeta"), b"rm").unwrap();
        fs::write(out_dir.join("libdemo-d1d1d1.rlib"), b"rl").unwrap();
        // A producing-build .d: volatile target side, real dep side (+ an env-dep line).
        fs::write(
            out_dir.join("demo-d1d1d1.d"),
            format!("/OLD/out/libdemo-d1d1d1.rmeta: {src_str}\n\n{src_str}:\n\n# env-dep:FLUX_T5_ROUNDTRIP=demo\n"),
        ).unwrap();

        let args: Vec<String> = vec![
            "--crate-name".into(), "demo".into(),
            "--emit=dep-info,metadata,link".into(),
            "-C".into(), "extra-filename=-d1d1d1".into(),
            "--out-dir".into(), out_dir.to_string_lossy().to_string(),
            src_str.clone(),
        ];
        let key = flux_cache::compute_hash(Some(&src_str), &args);
        let entry = collect_outputs(&args, &key);
        assert!(entry.outputs.contains_key("d"), "collect must capture the .d — got {:?}", entry.outputs);

        fs::remove_dir_all(&out_dir).unwrap();
        fs::create_dir_all(&out_dir).unwrap();
        assert!(apply_cached_outputs(&entry, &args), "hit with valid dep-info must apply");
        let restored = fs::read_to_string(out_dir.join("demo-d1d1d1.d")).unwrap();
        assert!(restored.contains(&src_str), "restored .d must list the real source dep");
        assert!(restored.contains(out_dir.to_string_lossy().as_ref()), "target side must be rewritten to THIS out-dir");
        assert!(!restored.contains("/OLD/out/"), "producing build's volatile out-dir must be gone");
        assert!(restored.contains("# env-dep:FLUX_T5_ROUNDTRIP=demo"), "env-dep lines must survive verbatim");
        fs::remove_dir_all(&workspace).ok();
    }

    /// A compile of `lib.rs` with one extra dependency named in its dep-info. Returns (args, key, out_dir, workspace).
    fn t6_unit(label: &str, extra_dep: &str) -> (Vec<String>, String, PathBuf, PathBuf) {
        let workspace = tmp_dir(label);
        let out_dir = workspace.join("out");
        fs::create_dir_all(&out_dir).unwrap();
        let src_file = workspace.join("src").join("lib.rs");
        fs::create_dir_all(src_file.parent().unwrap()).unwrap();
        fs::write(&src_file, b"pub const PAGE: &str = include_str!(\"page.html\");").unwrap();
        let src_str = src_file.to_string_lossy().to_string();
        let extra = extra_dep.replace("{ws}", &workspace.to_string_lossy());
        fs::write(out_dir.join("libt6-a6a6.rmeta"), b"rm").unwrap();
        fs::write(out_dir.join("libt6-a6a6.rlib"), b"rl").unwrap();
        fs::write(
            out_dir.join("t6-a6a6.d"),
            format!("/OLD/out/libt6-a6a6.rmeta: {src_str} {extra}\n\n{src_str}:\n{extra}:\n"),
        ).unwrap();
        let args: Vec<String> = vec![
            "--crate-name".into(), "t6".into(),
            "--emit=dep-info,metadata,link".into(),
            "-C".into(), "extra-filename=-a6a6".into(),
            "--out-dir".into(), out_dir.to_string_lossy().to_string(),
            src_str.clone(),
        ];
        let key = flux_cache::compute_hash(Some(&src_str), &args);
        (args, key, out_dir, workspace)
    }

    fn t6_wipe(out_dir: &Path) {
        fs::remove_dir_all(out_dir).unwrap();
        fs::create_dir_all(out_dir).unwrap();
    }

    /// T6 (2026-11-05): an edited `include_str!` asset must force a recompile. It left the key unchanged, so
    /// a library crate came back from the cache with the old content in it.
    #[test]
    fn included_asset_edit_is_miss() {
        iso();
        let _cwd = cwd_guard();
        let (args, key, out_dir, workspace) = t6_unit("t6asset", "{ws}/src/page.html");
        let asset = workspace.join("src").join("page.html");
        fs::write(&asset, b"first").unwrap();
        let entry = collect_outputs(&args, &key);
        t6_wipe(&out_dir);

        assert!(apply_cached_outputs(&entry, &args), "unchanged asset: hit");
        t6_wipe(&out_dir);
        fs::write(&asset, b"second").unwrap();
        assert!(!apply_cached_outputs(&entry, &args), "edited asset: must recompile");
        assert_eq!(fs::read_dir(&out_dir).unwrap().count(), 0, "a refused restore writes nothing");
        fs::remove_file(&asset).unwrap();
        assert!(!apply_cached_outputs(&entry, &args), "deleted asset: must recompile");
        fs::remove_dir_all(&workspace).ok();
    }

    /// T6: a module from outside the root's directory (`#[path]`, `include!`) is invisible to the key too,
    /// including one reached through `..`, which looks like it is under `src/`.
    #[test]
    fn module_outside_the_tree_edit_is_miss() {
        iso();
        let _cwd = cwd_guard();
        let (args, key, out_dir, workspace) = t6_unit("t6module", "{ws}/src/../outside/m.rs");
        let module = workspace.join("outside").join("m.rs");
        fs::create_dir_all(module.parent().unwrap()).unwrap();
        fs::write(&module, b"pub const V: u8 = 1;").unwrap();
        let entry = collect_outputs(&args, &key);
        t6_wipe(&out_dir);
        assert!(apply_cached_outputs(&entry, &args), "unchanged module: hit");
        t6_wipe(&out_dir);
        fs::write(&module, b"pub const V: u8 = 2;").unwrap();
        assert!(!apply_cached_outputs(&entry, &args), "edited outside module: must recompile");
        fs::remove_dir_all(&workspace).ok();
    }

    /// T6: an entry stored before this gate has no sidecar. With unkeyed inputs it cannot be verified: a miss.
    #[test]
    fn unkeyed_input_without_sidecar_is_miss() {
        iso();
        let _cwd = cwd_guard();
        let (args, key, out_dir, workspace) = t6_unit("t6legacy", "{ws}/src/page.html");
        fs::write(workspace.join("src").join("page.html"), b"first").unwrap();
        let entry = collect_outputs(&args, &key);
        t6_wipe(&out_dir);
        fs::remove_file(inputs_sidecar_for(&key)).unwrap();
        assert!(!apply_cached_outputs(&entry, &args));
        fs::remove_dir_all(&workspace).ok();
    }

    /// A tiny `ar` archive with one member; `date` is what a second run of `ar` would write differently.
    fn t7_archive(path: &Path, member: &[u8], date: &str) {
        let mut b = b"!<arch>\n".to_vec();
        b.extend_from_slice(format!("{:<16}{:<12}{:<6}{:<6}{:<8}{:<10}`\n", "c.o/", date, "0", "0", "100644", member.len()).as_bytes());
        b.extend_from_slice(member);
        if member.len() % 2 == 1 { b.push(b'\n'); }
        fs::write(path, b).unwrap();
    }

    /// T7: a crate that packs in a C library must be built again when only the C code changed, and must NOT be when the
    /// same C code was merely compiled again (another date in the archive), also from another folder.
    #[test]
    fn changed_c_library_is_miss_and_the_same_one_made_again_is_a_hit() {
        iso();
        let _cwd = cwd_guard();
        let (mut args, key, out_dir, workspace) = t6_unit("t7clib", "{ws}/src/page.html");
        fs::write(workspace.join("src").join("page.html"), b"same").unwrap();
        let (native, elsewhere) = (workspace.join("build/one/out"), workspace.join("build/two/out"));
        fs::create_dir_all(&native).unwrap();
        fs::create_dir_all(&elsewhere).unwrap();
        t7_archive(&native.join("libc_part.a"), b"code one", "1700000000");
        args.extend(["-L".to_string(), format!("native={}", native.display()), "-l".into(), "static=c_part".into()]);
        let entry = collect_outputs(&args, &key);
        t6_wipe(&out_dir);
        assert!(apply_cached_outputs(&entry, &args), "unchanged library: hit");

        t6_wipe(&out_dir);
        t7_archive(&native.join("libc_part.a"), b"code one", "1800000000");
        assert!(apply_cached_outputs(&entry, &args), "same code, other date: hit");

        t6_wipe(&out_dir);
        t7_archive(&elsewhere.join("libc_part.a"), b"code one", "1800000000");
        let at = args.iter().position(|a| a.starts_with("native=")).unwrap();
        let mut moved = args.clone();
        moved[at] = format!("native={}", elsewhere.display());
        assert!(apply_cached_outputs(&entry, &moved), "same code in another folder: hit");

        t6_wipe(&out_dir);
        t7_archive(&native.join("libc_part.a"), b"code two", "1700000000");
        assert!(!apply_cached_outputs(&entry, &args), "changed C code: must recompile");
        assert_eq!(fs::read_dir(&out_dir).unwrap().count(), 0, "a refused restore writes nothing");

        t7_archive(&native.join("libc_part.a"), b"code one", "1700000000");
        fs::remove_file(native_sidecar_for(&key)).unwrap();
        assert!(!apply_cached_outputs(&entry, &args), "stored before T7: cannot be checked, must recompile");
        fs::remove_dir_all(&workspace).ok();
    }

    /// T7 reads only native search directories, and a damaged archive is compared by all its bytes.
    #[test]
    fn native_dirs_and_odd_archives() {
        let a = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert!(native_libs_digest(&a(&["-L", "dependency=/x/deps", "-L", "crate=/y"])).is_none());
        assert_eq!(native_search_dirs(&a(&["-L", "native=/n", "-Lall=/m", "-L", "/plain", "-L", "native=/n"])),
            [PathBuf::from("/n"), PathBuf::from("/m"), PathBuf::from("/plain")]);
        // a crate above a C library gets its -L flags but packs nothing in: left alone
        let above = a(&["-L", "dependency=/t/deps", "-L", "native=/t/build/zsys-1/out"]);
        assert!(native_dirs_to_check(&above, None).is_empty());
        assert!(native_dirs_to_check(&above, Some(Path::new("/t/build/mine-2/out"))).is_empty());
        // the crate whose own build script made the library, with and without an -l flag
        assert_eq!(native_dirs_to_check(&above, Some(Path::new("/t/build/zsys-1/out"))), [PathBuf::from("/t/build/zsys-1/out")]);
        let cmake = a(&["-L", "native=/t/build/zsys-1/out/lib"]);
        assert_eq!(native_dirs_to_check(&cmake, Some(Path::new("/t/build/zsys-1/out"))).len(), 1);
        assert_eq!(native_dirs_to_check(&a(&["-L", "native=/usr/lib", "-lstatic=z"]), None).len(), 1);
        let d = tmp_dir("t7odd");
        let (p, q) = (d.join("a.a"), d.join("b.a"));
        fs::write(&p, b"!<arch>\nthis is no header at all").unwrap();
        fs::write(&q, b"!<arch>\nthis is no header at ALL").unwrap();
        assert_ne!(native_file_digest(&p), native_file_digest(&q));
        fs::remove_dir_all(&d).ok();
    }

    /// T6 must not cost ordinary crates anything: `.rs` modules under the root are already in the key, so an
    /// entry for such a unit stays valid with no sidecar at all, and old entries keep hitting after this ships.
    #[test]
    fn modules_under_the_root_need_no_sidecar() {
        iso();
        let _cwd = cwd_guard();
        let (args, key, out_dir, workspace) = t6_unit("t6plain", "{ws}/src/sub/mod.rs");
        let module = workspace.join("src").join("sub").join("mod.rs");
        fs::create_dir_all(module.parent().unwrap()).unwrap();
        fs::write(&module, b"pub const V: u8 = 1;").unwrap();
        let entry = collect_outputs(&args, &key);
        t6_wipe(&out_dir);
        fs::remove_file(inputs_sidecar_for(&key)).unwrap();
        assert!(apply_cached_outputs(&entry, &args));
        fs::remove_dir_all(&workspace).ok();
    }

    /// T5 (2026-10-19, the sigil-r3 incident): a unit compiled under `SIGIL_NET_ID=sigil-g2`
    /// must NOT be restored into a build whose environment says `sigil-r3` — same source, same
    /// flags, a different `env!()`. The refused restore writes nothing; the matching one applies.
    #[test]
    fn env_dep_mismatch_is_miss() {
        iso();
        let _cwd = cwd_guard();
        let workspace = tmp_dir("envdep");
        let out_dir = workspace.join("out");
        fs::create_dir_all(&out_dir).unwrap();
        let src_file = workspace.join("src").join("lib.rs");
        fs::create_dir_all(src_file.parent().unwrap()).unwrap();
        fs::write(&src_file, b"pub const NET: &str = env!(\"FLUX_T5_NET\");").unwrap();
        let src_str = src_file.to_string_lossy().to_string();
        fs::write(out_dir.join("libnet-e5e5e5.rmeta"), b"rm-g2").unwrap();
        fs::write(out_dir.join("libnet-e5e5e5.rlib"), b"rl-g2").unwrap();
        fs::write(
            out_dir.join("net-e5e5e5.d"),
            format!("/OLD/out/libnet-e5e5e5.rmeta: {src_str}\n\n{src_str}:\n\n# env-dep:FLUX_T5_NET=sigil-g2\n# env-dep:FLUX_T5_ABSENT\n# env-dep:OUT_DIR=/OLD/target/build/net-1/out\n"),
        ).unwrap();
        let args: Vec<String> = vec![
            "--crate-name".into(), "net".into(),
            "--emit=dep-info,metadata,link".into(),
            "-C".into(), "extra-filename=-e5e5e5".into(),
            "--out-dir".into(), out_dir.to_string_lossy().to_string(),
            src_str.clone(),
        ];
        let key = flux_cache::compute_hash(Some(&src_str), &args);
        let entry = collect_outputs(&args, &key);
        fs::remove_dir_all(&out_dir).unwrap();
        fs::create_dir_all(&out_dir).unwrap();
        std::env::remove_var("FLUX_T5_ABSENT");

        std::env::set_var("FLUX_T5_NET", "sigil-r3");
        assert!(!apply_cached_outputs(&entry, &args), "a g2 compile must not restore into an r3 build");
        assert_eq!(fs::read_dir(&out_dir).unwrap().count(), 0, "a refused restore writes nothing");

        std::env::remove_var("FLUX_T5_NET");
        assert!(!apply_cached_outputs(&entry, &args), "set at compile time, unset now: miss");

        std::env::set_var("FLUX_T5_NET", "sigil-g2");
        std::env::set_var("FLUX_T5_ABSENT", "1");
        assert!(!apply_cached_outputs(&entry, &args), "unset at compile time, set now: miss");

        std::env::remove_var("FLUX_T5_ABSENT");
        assert!(apply_cached_outputs(&entry, &args), "same values (OUT_DIR path aside): hit");
        assert_eq!(fs::read(out_dir.join("libnet-e5e5e5.rlib")).unwrap(), b"rl-g2");
        std::env::remove_var("FLUX_T5_NET");
        fs::remove_dir_all(&workspace).ok();
    }

    #[test]
    fn env_dep_unescape_inverts_rustc() {
        assert_eq!(unescape_env_dep(r"a\\b\nc\rd"), "a\\b\nc\rd");
        assert_eq!(unescape_env_dep("plain"), "plain");
        assert_eq!(unescape_env_dep(r"tail\\"), "tail\\");
    }

    /// T3-fix healing path: a pre-fix entry (no "d" blob) served to a dep-info-emitting invocation
    /// is a MISS — real rustc then re-stores the entry complete. Without this gate the hit would
    /// re-poison the fingerprint (the sigil 216s no-op bug).
    #[test]
    fn legacy_entry_without_dep_info_is_miss() {
        iso();
        let _cwd = cwd_guard();
        let workspace = tmp_dir("legacy-d");
        let out_dir = workspace.join("out");
        fs::create_dir_all(&out_dir).unwrap();
        let src_file = workspace.join("src").join("lib.rs");
        fs::create_dir_all(src_file.parent().unwrap()).unwrap();
        fs::write(&src_file, b"// legacy").unwrap();
        let src_str = src_file.to_string_lossy().to_string();
        fs::write(out_dir.join("libdemo-e2e2e2.rmeta"), b"rm").unwrap();
        fs::write(out_dir.join("libdemo-e2e2e2.rlib"), b"rl").unwrap();
        // NO .d in out_dir → collect stores a legacy-shaped entry without a "d" blob.
        let args: Vec<String> = vec![
            "--crate-name".into(), "demo".into(),
            "--emit=dep-info,metadata,link".into(),
            "-C".into(), "extra-filename=-e2e2e2".into(),
            "--out-dir".into(), out_dir.to_string_lossy().to_string(),
            src_str.clone(),
        ];
        let key = flux_cache::compute_hash(Some(&src_str), &args);
        let entry = collect_outputs(&args, &key);
        assert!(!entry.outputs.contains_key("d"));
        assert!(!apply_cached_outputs(&entry, &args), "dep-info-emitting hit without a .d blob must MISS");
        fs::remove_dir_all(&workspace).ok();
    }

    /// T3-fix fail-closed: a stored .d referencing paths that don't exist here (cross-workspace /
    /// deleted sources) is unverifiable — MISS, never a guess. This is the exact hazard the
    /// original T3 removal was guarding against, kept fixed.
    #[test]
    fn dep_info_foreign_paths_is_miss() {
        iso();
        let _cwd = cwd_guard();
        let workspace = tmp_dir("foreign-d");
        let out_dir = workspace.join("out");
        fs::create_dir_all(&out_dir).unwrap();
        let src_file = workspace.join("src").join("lib.rs");
        fs::create_dir_all(src_file.parent().unwrap()).unwrap();
        fs::write(&src_file, b"// foreign").unwrap();
        let src_str = src_file.to_string_lossy().to_string();
        fs::write(out_dir.join("libdemo-f3f3f3.rmeta"), b"rm").unwrap();
        fs::write(out_dir.join("libdemo-f3f3f3.rlib"), b"rl").unwrap();
        fs::write(
            out_dir.join("demo-f3f3f3.d"),
            format!("/OLD/out/libdemo-f3f3f3.rmeta: {src_str} /nonexistent-flux-test/gone.rs\n"),
        ).unwrap();
        let args: Vec<String> = vec![
            "--crate-name".into(), "demo".into(),
            "--emit=dep-info,metadata,link".into(),
            "-C".into(), "extra-filename=-f3f3f3".into(),
            "--out-dir".into(), out_dir.to_string_lossy().to_string(),
            src_str.clone(),
        ];
        let key = flux_cache::compute_hash(Some(&src_str), &args);
        let entry = collect_outputs(&args, &key);
        assert!(entry.outputs.contains_key("d"));
        fs::remove_dir_all(&out_dir).unwrap();
        fs::create_dir_all(&out_dir).unwrap();
        assert!(!apply_cached_outputs(&entry, &args), "unverifiable dep paths must MISS");
        fs::remove_dir_all(&workspace).ok();
    }

    #[test]
    fn stable_key_survives_volatile_args() {
        iso();
        let _cwd = cwd_guard();
        // 0.33 core property: blobs+entry are keyed on the STABLE cache_key, so a
        // hit succeeds even when the raw rustc args differ (e.g. a different absolute
        // --extern path) — the cross-workspace / post-clean reuse case. Pre-fix the
        // blob dir was keyed on a raw-args hash that embedded those paths, so apply
        // could never find the blobs when the args varied.
        let workspace = tmp_dir("stablekey");
        let out_dir = workspace.join("out");
        fs::create_dir_all(&out_dir).unwrap();
        let src_file = workspace.join("src").join("lib.rs");
        fs::create_dir_all(src_file.parent().unwrap()).unwrap();
        fs::write(&src_file, b"// x").unwrap();
        fs::write(out_dir.join("libdemo-deadbeef.rmeta"), b"meta").unwrap();
        fs::write(out_dir.join("libdemo-deadbeef.rlib"), b"lib").unwrap();
        // T2c-era update: cross-workspace reuse holds when the dep keeps its FILENAME
        // identity (lib<crate>-<metahash>) and byte-identical content at a different
        // absolute path. Two fake workspaces, same dep file in both.
        let ws1_deps = workspace.join("ws1").join("deps");
        let ws2_deps = workspace.join("ws2").join("deps");
        fs::create_dir_all(&ws1_deps).unwrap();
        fs::create_dir_all(&ws2_deps).unwrap();
        fs::write(ws1_deps.join("libserde-AAAA.rlib"), b"identical dep bytes").unwrap();
        fs::write(ws2_deps.join("libserde-AAAA.rlib"), b"identical dep bytes").unwrap();
        let orig_cwd = std::env::current_dir().unwrap();
        std::env::set_current_dir(&workspace).unwrap();

        let args1: Vec<String> = vec![
            "--crate-name".into(), "demo".into(),
            "-C".into(), "extra-filename=-deadbeef".into(),
            "--extern".into(), format!("serde={}", ws1_deps.join("libserde-AAAA.rlib").display()),
            "--out-dir".into(), out_dir.to_string_lossy().to_string(),
            src_file.to_string_lossy().to_string(),
        ];
        // Same logical compile, DIFFERENT absolute --extern path (a second workspace),
        // same dep identity + content — the closure sidecar verifies and passes.
        let args2: Vec<String> = vec![
            "--crate-name".into(), "demo".into(),
            "-C".into(), "extra-filename=-deadbeef".into(),
            "--extern".into(), format!("serde={}", ws2_deps.join("libserde-AAAA.rlib").display()),
            "--out-dir".into(), out_dir.to_string_lossy().to_string(),
            src_file.to_string_lossy().to_string(),
        ];
        const STABLE: &str = "stable-cache-key-deadbeef";
        let entry = collect_outputs(&args1, STABLE);
        assert_eq!(entry.source_hash, STABLE);
        assert!(blob_dir_for(STABLE).exists(), "blobs must live under the stable key");

        fs::remove_dir_all(&out_dir).unwrap();
        fs::create_dir_all(&out_dir).unwrap();
        // apply with args2 (different abs paths, same dep identity+bytes) — succeeds
        // because the blob dir is keyed on entry.source_hash == STABLE and the T2c
        // closure sidecar verifies the ws2 dep is byte-identical to what was recorded.
        assert!(apply_cached_outputs(&entry, &args2),
            "stable-key hit must restore when volatile args move but dep identity+content match");
        assert_eq!(fs::read(out_dir.join("libdemo-deadbeef.rmeta")).unwrap(), b"meta");

        std::env::set_current_dir(&orig_cwd).unwrap();
        fs::remove_dir_all(&workspace).ok();
    }

    #[test]
    fn apply_returns_false_when_blob_dir_missing() {
        iso();
        let _cwd = cwd_guard();
        let workspace = tmp_dir("missing");
        let orig_cwd = std::env::current_dir().unwrap();
        std::env::set_current_dir(&workspace).unwrap();

        let args: Vec<String> = vec![
            "--crate-name".into(), "demo".into(),
            "--out-dir".into(), workspace.join("out").to_string_lossy().to_string(),
            workspace.join("src.rs").to_string_lossy().to_string(),
        ];
        let entry = flux_cache::CacheEntry {
            source_hash: "fakehash".into(),
            args_hash: "fakehash".into(),
            outputs: vec![("rmeta".into(), "libdemo-xyz.rmeta".into())].into_iter().collect(),
            rustc_version: RUSTC_VERSION.into(),
            timestamp: 0,
        };
        let applied = apply_cached_outputs(&entry, &args);
        assert!(!applied, "apply succeeded when blob dir doesn't exist");

        std::env::set_current_dir(&orig_cwd).unwrap();
        fs::remove_dir_all(&workspace).ok();
    }

    #[test]
    fn apply_returns_false_when_entry_empty() {
        let args: Vec<String> = vec!["--out-dir".into(), "/tmp/x".into()];
        let entry = flux_cache::CacheEntry {
            source_hash: "".into(),
            args_hash: "".into(),
            outputs: HashMap::new(),
            rustc_version: RUSTC_VERSION.into(),
            timestamp: 0,
        };
        assert!(!apply_cached_outputs(&entry, &args));
    }

    #[test]
    fn t2_required_exts_and_link_rejection() {
        iso();
        // T2: --emit drives required artifacts, and a metadata-only entry is REFUSED for a link pass
        // (the rc=101 root: serving a .rmeta-only entry to a --emit=link unit leaves no .rlib).
        assert_eq!(required_exts(&["--emit=link".to_string()]), vec!["rlib"]);
        assert_eq!(required_exts(&["--emit=metadata".to_string()]), vec!["rmeta"]);
        assert_eq!(required_exts(&["--emit".to_string(), "link,dep-info=/x.d".to_string()]), vec!["rlib"]);
        let meta_only = flux_cache::CacheEntry {
            source_hash: "k".into(), args_hash: "k".into(),
            outputs: vec![("rmeta".to_string(), "libdemo-x.rmeta".to_string())].into_iter().collect(),
            rustc_version: RUSTC_VERSION.into(), timestamp: 0,
        };
        let link: Vec<String> = vec!["--crate-name".into(), "demo".into(), "--emit=link".into(),
                                     "--out-dir".into(), "/tmp/x".into()];
        assert!(!apply_cached_outputs(&meta_only, &link),
            "T2: a metadata-only entry must NOT satisfy a --emit=link pass");
        // T2b: extra-filename extraction (both forms), used for the post-restore exact-name guard.
        assert_eq!(find_extra_filename(&["-C".into(), "extra-filename=-361b6c44".into()]), "-361b6c44");
        assert_eq!(find_extra_filename(&["-Cextra-filename=-cf571322".into()]), "-cf571322");
        assert_eq!(find_extra_filename(&["--crate-name".into(), "demo".into()]), "");
    }

    #[test]
    fn t4_extra_link_artifact_names() {
        let a = |v: &[&str]| -> Vec<String> { v.iter().map(|s| s.to_string()).collect() };
        let base = ["--crate-name", "if_watch", "-C", "extra-filename=-0f49", "--emit=dep-info,metadata,link"];
        let with = |extra: &[&str]| { let mut v = a(&base); v.extend(a(extra)); v };
        assert_eq!(extra_link_artifacts(&with(&["--crate-type", "cdylib", "--crate-type", "lib"])),
                   vec!["libif_watch-0f49.so"]);
        assert_eq!(extra_link_artifacts(&with(&["--crate-type", "lib"])), Vec::<String>::new());
        assert_eq!(extra_link_artifacts(&with(&["--crate-type", "cdylib", "--target", "x86_64-pc-windows-gnu"])),
                   vec!["if_watch-0f49.dll"]);
        assert_eq!(extra_link_artifacts(&with(&["--crate-type=staticlib", "--target=x86_64-pc-windows-msvc"])),
                   vec!["if_watch-0f49.lib"]);
        assert_eq!(extra_link_artifacts(&with(&["--crate-type", "cdylib", "--target", "aarch64-apple-darwin"])),
                   vec!["libif_watch-0f49.dylib"]);
        assert_eq!(extra_link_artifacts(&with(&["--crate-type", "cdylib", "--target", "wasm32-unknown-unknown"])),
                   vec!["if_watch-0f49.wasm"]);
        // A metadata-only pass of the same unit writes no shared object: nothing extra required.
        let mut meta = with(&["--crate-type", "cdylib", "--crate-type", "lib"]);
        meta.retain(|s| !s.starts_with("--emit"));
        meta.push("--emit=metadata".into());
        assert!(extra_link_artifacts(&meta).is_empty());
    }

    /// T4: a cdylib+lib unit (if-watch's shape) round-trips its .so, and an entry stored before T4
    /// (rlib only) is a MISS instead of a hit that leaves cargo's expected output missing forever.
    #[test]
    fn t4_cdylib_roundtrip_and_rlib_only_entry_misses() {
        iso();
        let _cwd = cwd_guard();
        let workspace = tmp_dir("cdylib");
        let out_dir = workspace.join("out");
        fs::create_dir_all(&out_dir).unwrap();
        let src = workspace.join("lib.rs");
        fs::write(&src, b"// cdylib").unwrap();
        fs::write(out_dir.join("libdemo-c4c4.rlib"), b"rl").unwrap();
        fs::write(out_dir.join("libdemo-c4c4.so"), b"shared object").unwrap();
        let args: Vec<String> = vec![
            "--crate-name".into(), "demo".into(),
            "--crate-type".into(), "cdylib".into(), "--crate-type".into(), "lib".into(),
            "--emit=link".into(),
            "-C".into(), "extra-filename=-c4c4".into(),
            "--out-dir".into(), out_dir.to_string_lossy().to_string(),
            src.to_string_lossy().to_string(),
        ];
        let key = flux_cache::compute_hash(Some(&src.to_string_lossy()), &args);
        let entry = collect_outputs(&args, &key);
        assert!(entry.outputs.contains_key("x:libdemo-c4c4.so"), "collect must store the .so — got {:?}", entry.outputs);

        fs::remove_dir_all(&out_dir).unwrap();
        fs::create_dir_all(&out_dir).unwrap();
        assert!(apply_cached_outputs(&entry, &args), "complete cdylib entry must apply");
        assert_eq!(fs::read(out_dir.join("libdemo-c4c4.so")).unwrap(), b"shared object");
        assert!(out_dir.join("libdemo-c4c4.rlib").exists());

        let mut rlib_only = entry.clone();
        rlib_only.outputs.retain(|k, _| !k.starts_with("x:"));
        fs::remove_dir_all(&out_dir).unwrap();
        fs::create_dir_all(&out_dir).unwrap();
        assert!(!apply_cached_outputs(&rlib_only, &args),
            "T4: an rlib-only entry must NOT satisfy a cdylib link pass");
        fs::remove_dir_all(&workspace).ok();
    }

    #[test]
    fn t2c_extern_dep_paths_and_sidecar() {
        iso();
        let deps = extern_dep_paths(&[
            "--extern".into(), "libc=/x/deps/liblibc-361b.rmeta".into(),
            "--extern".into(), "noeq".into(), // malformed (no '='), skipped
            "--extern".into(), "http=/y/deps/libhttp-cc42.rlib".into(),
        ]);
        assert_eq!(deps.len(), 2);
        assert_eq!(deps[0], ("liblibc-361b.rmeta".to_string(), "/x/deps/liblibc-361b.rmeta".to_string()));
        assert_eq!(deps[1].0, "libhttp-cc42.rlib");
        assert!(closure_sidecar_for("abc123").ends_with("closure/abc123"));
    }
}
