# Flux Foundation — Commit Log & Changelog

## v0.46.4 — A changed embedded file never brings back the old library (2026-12-21)

`fluxc self-update` — please update, this one is about correctness.

- **The mistake.** A library can carry other files inside it: a text or a picture (`include_str!`, `include_bytes!`), a module
  from another folder (`#[path]`), generated code (`include!`). When only such a file changed, Flux could hand back the
  library it had built from the old file, without a warning. Plain cargo was right; Flux was not.
- **The fix.** Flux now remembers the content of every file the compiler read, not only the source files, and checks them
  before it hands anything back. If it cannot check, it builds.
- **Who was affected.** Projects where a *library* embeds a file, on 0.36 to 0.46.3. If you are unsure about a program you
  built, delete the `target` folder, update Flux, and build again.
- **A new test guards every release**: twelve kinds of change, and after each one the finished program must say what the
  files say, with the build folder kept and with it deleted.

Also here: the `flux-guardian` crate (run only what its maker signed). `fluxc` itself does not use it yet.

Not in this release: the uncommitted work other lanes keep in the shared tree.

## v0.46.3 — The hints after a build tell the truth (2026-12-16)

`fluxc self-update`

- **Flux no longer blames you for what it does itself.** After a clean, Flux brings libraries back from memory and makes
  finished programs again, because it never stores those. The hint below the build called that a problem with your
  settings. Now it says what happened: "33 pieces from memory, 8 built", and why the 8 were made again.
- **A rebuild that follows your own edit is not called a mystery.** When you change one crate, the crates that use it are
  built again. Flux said nothing had changed. Now it stays quiet, or tells you how far the edit reached.
- **The first build in a folder gets no advice about "one change".** Nobody had changed anything.
- If nothing was edited and pieces are built again anyway, Flux still says so, with the usual reasons. After a clean it says
  instead that Flux should have remembered them, and how to see what it missed.

Only the words after a build changed. What is built, stored and restored is the same as in 0.46.2.

Not in this release: the uncommitted work other lanes keep in the shared tree.

## v0.46.2 — The memory limit fits your computer (2026-12-16)

`fluxc self-update`

- **Flux builds on ordinary laptops again.** Since 0.43 every build needed 12 GB of free memory, and a release build
  20 GB. Those numbers were measured on our own server, which also runs two nodes, and they were wrong for everybody
  else: a laptop with 16 GB was refused its very first build. Now a tenth of the computer's memory is enough (15 percent for a
  release build, at most 4 and 6 GB). If there really is too little, Flux says so in plain words and tells you how to go on.
- **Flux builds on a Mac.** A Mac does not answer the question the way Linux does, and no answer counted as a reason to stop,
  so every build was refused. Now it simply builds. Tried on a machine that gives no figures, not yet on a real Mac.
- **A server keeps its strict limit** where one of our nodes is installed (running or not), where you name services in
  `FLUX_GUARD_UNITS`, and in a container on a machine with 48 GB or more, because the services around it cannot be seen.
- `FLUX_GUARD_MEM_GB`, `FLUX_GUARD=warn` and `FLUX_GUARD=0` work as before, and win over all of this.

Not in this release: the uncommitted work other lanes keep in the shared tree.

## v0.46.1 — Two repairs: who signed this, and where your source goes (2026-12-15)

Please update: `fluxc self-update`.

- **`fluxc verify-proof` now says who signed, and refuses a receipt without a signature.** Up to 0.46.0 it answered
  "Verified" to a receipt whose signatures had been left blank, and to a receipt made by anybody at all, without
  showing whose it was. It also wrote "on-chain backed" when a receipt merely claimed a payment. Now an unsigned receipt
  is refused, the signer's code is shown, and a claimed payment is called a claim.
- **`--signer <code>`**: name the maker, and every other signer is refused. `fluxc agent-keygen` and `fluxc sign-artifact`
  print your own code, so you can publish it where people already trust you. A mistyped option is an error, never ignored.
  Receipts made by earlier versions still work.
- **`fluxc build --distributed` has no built-in build servers any more.** Up to 0.46.0 it copied your whole source folder to
  three of our own old servers, without checking that they were still ours. They are gone, and one of the addresses now
  answers with a key we do not know. If you ever used `--distributed` (or the MCP tool `flux_swarm_compile`) without naming
  servers of your own, treat what was in that folder as seen by others, and replace any passwords or keys in it. Ordinary
  builds never did this. Name your own servers with `FLUX_DIST_PEERS`; a server whose key has changed is refused.
- **No other tool points there either.** The search, store, Moltbook and peer-to-peer tools named the same old address. It is
  gone from all of Flux, and a test now fails if it comes back.

Not in this release: the uncommitted work other lanes keep in the shared tree.

## v0.46.0 — The read-along: Flux tells you what it is making, and draws it (2026-12-10)

Reading along with a build should be a pleasure. Until now it was a wall of machine talk.

- **A build is told in plain words.** When you type `fluxc build`, `check` or `test`, Flux says what it is making,
  about how long it usually takes, and what each piece does ("Right now: ring, which keeps connections private").
  It ends with what happened: what was made, what was already there, and whether something broken works again.
- **Mistakes are explained.** Rust's error comes through word for word, followed by one line of everyday language:
  "it needs a whole number there, and it was given text". Flux never guesses: an error it doesn't know gets no line.
- **Pictures in the terminal.** A garden that grows while it builds, "who worked when" at the end, and
  `fluxc draw blocks | chain | pieces | slowest | work | days`, or your own numbers: `… | fluxc draw -`.
- **At home in a good terminal.** No flicker (synchronized output), progress on the taskbar and in the window title,
  a soft bell when a build of more than 30 seconds is done, and a tidy window after Ctrl-C.
- **`fluxc story`** shows how the day has gone; `story log` the whole technical log; `story explain E0382` an error in
  plain words; `story line` one line for a status bar; `story off` / `story on`.
- **It steps aside for programs.** Scripts, CI, MCP callers and special formats (`--message-format`, `-v`, `-q`) get
  cargo's own output, unchanged. `FLUX_STORY=0` always does.
- **Editions.** All of it belongs to Flux Certified and to a new machine's first 7 days. After that the free edition
  has one full show a day, on the house, and then one short line when a build worked. Errors, tests and the technical
  log are never held back, and nothing is advertised after a failed build.
- `fluxc panel` is closed until the Control Panel is finished.

Not in this release: the uncommitted work other lanes keep in the shared tree.

## v0.45.0 — Editions: a free edition with a core limit, and Flux Certified (2026-12-08)

Flux stays free, with every feature. What changes is how many processor cores a build may use.

- **The free edition.** On a machine's first run Flux records the day. For 7 days it builds at
  full speed. After that a build runs at most 8 jobs at once. On a machine with 8 cores or fewer
  nothing changes, and nothing is printed.
- **Flux Certified.** A certificate, a small signed file, lifts the limit. Flux checks its
  signature against a key built into the program (Ed25519; a different key from the release key),
  so the check needs no website and no network. Details: https://fluxapp.xyz/license.html
- **New commands.** `fluxc license` shows which edition a machine runs; `fluxc license verify FILE`
  checks a certificate; `fluxc license install FILE` installs one; `fluxc panel` opens the Control
  Panel for a machine with a certificate. A certificate is looked for in `$FLUX_LICENSE_FILE`,
  `~/.flux/license/certificate.json` and `/etc/flux/certificate.json`.
- **Where it is applied.** In one place: the function every cargo that fluxc starts passes
  through sets the job count. A typed `-j` / `--jobs` above the limit is lowered to it.
- **It never fails a build.** Every error in the licence code means "free edition".
- **What it is not.** It is not a lock. Flux is MIT OR Apache-2.0, and plain cargo underneath is
  not limited. Builds spread over several machines are not covered by the limit yet.
- Measured with the built program on a throwaway project of 16 pieces that wait 3 s each, on a
  48-core server: full speed 3.3 s; limited 6.5 s (also with `-j 48` typed and with
  `CARGO_BUILD_JOBS=48`); with a valid certificate 3.3 s; with one letter of it changed 6.5 s.

Also in this release, committed since v0.44.0:

- **flux-moe**: a model's standing instructions file, sent as the system message; `think:false`
  is always sent to Ollama; a cut stream or an Ollama error line is reported as an error.
- **flux-legacy**: the referee no longer wedges on a reading kept through an outage; an offline
  supply census of a database copy; the producers ward and the decentralisation meter.
- **flux-swarm-secret**: a post-quantum payment envelope, X25519 + ML-KEM-768 (feature `pq768`).
- **flux-soneium**: Polygon (137) and existing-pair commands.
- **flux-skyskraber**: `future.rs`, 256 measured years folded for the 3D time machine.
- **flux-arxiv-latex**: new paper and brief generators.

Not in this release: the uncommitted work other lanes keep in the shared tree.

## v0.44.0 — The CODATA release: physics numbers you can recompute (2026-11-18)

Until now the physical constants in Flux were typed in by hand, and nothing checked them against
the source. This release embeds NIST's own CODATA tables, pins each one by its BLAKE3 hash, and
rebuilds the results that matter from them, so every number a paper or an MCP reply quotes can be
recomputed from bytes that cannot drift.

- **`flux_science::electromagnetism`** — NIST's CODATA 2018 and 2022 listings embedded
  (`include_str!`, pinned by `NIST_2018_BLAKE3` / `NIST_2022_BLAKE3`); the electromagnetic block rebuilt
  from four inputs (α⁻¹, R∞, mₑ/mₚ, aₑ) through the exact definitions of the 2019 SI. 12 tests pin
  what it found: every pure-power constant moved 2018 → 2022 by its integer power of α; the three α
  inputs (Cs 2018, Rb 2020, g−2 2023) disagree at χ² = 31 on 2 degrees of freedom, and widening their
  errors ×2.5 reproduces CODATA's 137.035999178(21); μ₀/(4π·10⁻⁷) − 1 goes from +3.6 σ (2018) to
  −0.8 σ (2022); the aₑ shift needs the updated tenth-order QED term. Binaries `codata_em` (the
  paper) and `codata_song_258` (refuses to write a lyric if a check fails).
- **`flux_science::antimatter_gravity`** — ALPHA-g, BASE and GBAR recomputed from CODATA 2022's matter
  constants (CODATA has no antiparticle rows; CPT carries the matter values over). A refit of ALPHA-g's
  Table 1 gives a balance of −0.752 g ± 0.064 from counting alone, so the 2023 measurement is limited
  by its systematics, not by the number of atoms. One `summary()` feeds both the paper and the MCP
  tool, and the paper binary regenerates the published paper byte-identical. 14 tests + 3.
- **Two new MCP tools, pure (no network, no files):** `flux_science_codata` — any CODATA row, the 2022
  value beside the 2018 value and the shift in 2018 standard deviations, both table hashes in every
  reply; it understands everyday names, NIST's abbreviations (mag., mom., gyromag.), symbols
  (case-sensitive: G is Newton's constant, g is standard gravity) and 60 aliases (α, ħ, μ₀, g−2, …).
  `flux_science_antimatter_gravity` — the paper's numbers, optionally one section.
- **`constants.rs` is now checked against the table:** the 11 hand-typed constants must equal their
  rows in the pinned NIST 2022 listing (10⁻¹⁴ relative). All 11 match.
- **fluxc-core drops an unused dependency on flux-science** (0 references in its source), so editing
  flux-science no longer recompiles fluxc-core (~15k lines) and the crates above it.
- **`fluxc test -p flux-science` is green again** (65 passed, 0 failed): `fisher::fuse`'s formula was
  indented four spaces in its doc comment, so rustdoc compiled it as a doctest and failed — red since
  2026-07-28, shipped that way in v0.43.0. Fenced as text; no code change.

Not in this release: the uncommitted work other lanes keep in the shared tree (flux-driver,
flux-legacy, fluxc-mcp ops/swarm, flux-skyskraber and paper generators) — it is theirs to finish and
commit.

## v0.43.0 — The PRINCE2 release: a roadmap that says when it went stale (2026-11-15)

The roadmap in `FLUX-MASTER-OVERVIEW.md` §8 was written on 2026-06-24 and never checked again. Five
months later nobody could say which items still mattered, and the v0.42.0 release itself had never
reached the main line: v0.5.2-dev still said 0.41.0 and a clean checkout could not even load its
workspace. This release adds the part of PRINCE2 that would have caught both, and nothing heavier.

- **`flux_legacy::control::prince2` + the `flux-roadmap` CLI** — PRINCE2 Agile control for a roadmap, on
  top of the existing operator plan (`control.rs`):
  - *manage by stages*: a stage closes at its gate, and `end-stage` refuses while an exception is undecided;
  - *manage by exception*: tolerances per board, stage or item (defaults: 8 h, ≥ 12 GB free memory,
    ≤ 20 files, and any money move or production touch asks the board). `check` turns a forecast that
    breaks one into an exception report; `decide` only RECORDS the board's word;
  - *continued business justification*: every item states its benefit and the day it was last checked;
    the highlight report lists benefits not re-checked in 30 days, and an item without a benefit is refused;
  - *product-based planning*: every item names its done-check (one command that proves it runs);
  - `import-overview` puts an old roadmap table in front of the board, dated as written.
  The first board is `ROADMAP-PRINCE2.json`: `flux-roadmap --board ROADMAP-PRINCE2.json show`.
- **`flux_sigil_kgauge` names the chain the node names.** It said `sigil-g2` (hardcoded) and judged the
  live g3 chain against g2's 0.83 blk/s, reporting a 9.7× block-rate deviation on a healthy chain. The
  network now comes from `/v1/shielded/anchor`, and the target follows it (g3 = 8.0, re-derived
  2026-11-15: 481 blocks / 60 s). Diagnostic only; K_C and K_fix are unchanged.
- **The main line carries v0.42.0.** Its 5 commits (signed releases, SIGIL key 2 in `flux_release_check`,
  the install guard, the `sigil-rpc-wasm` exclusion, the ledger stamp) are merged into v0.5.2-dev.

Also first released here (on the main line since v0.42.0 branched): the cortex **fold** (one action per
crease, every site kept; 2,863 → 544), `fluxc magic` + `stardust` (guarded builds, binary provenance,
arm64 stamp fix), libp2p connection limits, flux-legacy `money`/`referee`/`shadow` wards and the health
fix, `fluxc serve` reading only the newest event files, flux-soneium Base + Base Sepolia, flux-commerce,
the skyskraber treasury rules, and the CODATA paper/song generators.

## v0.42.0 — Signed releases (2026-10-23)

Until now a Flux release was trusted on TLS alone. `fluxc self-update` curl'ed `fluxc-musl-x64` straight
into `~/.flux/bin/fluxc` with no check, and `auto-update` compared a sha256 from an UNSIGNED manifest served
by the same machine — whoever could change the binary could change the hash beside it. That machine had
third parties with root from July to September 2026, and the channels disagreed three ways (quillon.xyz
0.28.0, fluxapp.xyz 0.36.0, the self-update file 0.40.0).

- **Every release manifest is signed** (Ed25519, pinned key `e9b6aecec3531889a49d39e148663187b3bf728ec178429aa75c50580d20d78a`,
  detached `<manifest>.sig`). `fluxc release` refuses a seed whose public key is not the pinned one, writes the
  signature before the manifest, publishes identical bytes (versioned + stable `fluxc-musl-x64`) to both download
  roots and re-verifies what landed. SIGIL products are refused: they have their own signed ceremony.
- **`fluxc self-update` and `fluxc auto-update` install only what a verified manifest names** (hash + size), and
  refuse to write through a symlink or over a cargo build output — on Epsilon `~/.flux/bin/fluxc` is a symlink to
  the shared development build.
- **`flux_release_check`** checks sigil-* manifests against SIGIL release key 2 (`.sig2`) and everything else
  against the Flux key.
- **`setup-flux.sh`** installs the prebuilt binary only after the signature (python3 `cryptography` or OpenSSL 3)
  and the sha256 check out; otherwise it builds from source.
- Measured: a local dry run (`dryrun-flux-release.sh`) 21/21 — publish + mirror, auto-update download + apply,
  self-update, symlink and build-output refusals, tampered manifest, missing `.sig`, swapped binary.

Also in this release: everything under "Unreleased on v0.5.2-dev" below.

## Unreleased on v0.5.2-dev — What SIGIL taught the compiler (2026-09-13)

Two weeks of SIGIL work (g2 → shielded sends → 100 blk/s) used Flux for every build,
serve, release and swarm step. The retro `docs/FLUX_SIGIL_RETRO_2026-09-13.md` ranks
what Flux itself cost, each item traced to a dated incident. The pattern: a tool that
answers "fine" when the truth is "absent" — a 200 where a 404 belonged, a green where an
UNVERIFIED belonged, a panic where a quiet exit belonged. Fixed here:

### `fluxc wire-audit` + `flux_wire_audit` — serde attributes bincode can never decode (new)
- `flux-graph::wire_safety`: W1 internally-tagged, W2 untagged, W3 flatten (all decoded
  via `deserialize_any`, which bincode/postcard cannot answer — encodes, never decodes),
  W4 `skip_serializing_if` (zero bytes on skip, decoder still reads one). Five SIGIL
  incidents were exactly these; the last one parked a follower 6 M blocks behind on a
  payload that arrived complete.
- Two tiers: DIRECT (the crate depends on the codec itself → fails the gate, exit 1) and
  REVIEW (codec reachable only via a dependent crate → listed; `--strict` fails on it).
  `// flux-wire: allow` on/above the attribute silences a deliberate one.
- Measured: flux tree 0 direct / 10 review (all JSON wires); SIGIL tree 4 direct / 20
  review — and the review list contains `sigil-events/src/lib.rs:56 #[serde(tag = "kind")]`,
  the exact type behind the 09-11 stall. Markers for the known-JSON ones are a sigil task.

### flux-graph resolves the SIGIL workspace again
- Dev-dependencies were folded into the build DAG, so cargo-legal dev cycles made
  `resolve_workspace` refuse the whole sigil tree ("Cycle detected") — `fluxc xray`,
  `agility`, `api_generate` and the new audit were all blind there. `Dependency.dev` is
  now parsed and excluded from build edges; the cycle error names the crates on the loop
  (`Cycle detected: b → c → b`) instead of "crate involves dependency loop".

### `flux_release_check` reads SIGIL manifests and verifies the signature
- `ReleaseManifest` tolerates `blake3_hex`-only manifests (`sha256_hex`, `released_at_us`,
  `publisher` default; `channel`/`flux_rev`/`source_tag`/`targets` kept) — it failed with
  `missing field sha256_hex` on every sigil-top manifest since 09-02. The live manifest
  body is now a unit test.
- `sigil-*` products resolve to `https://sigilgraph.org/downloads` (two projects, two
  homes); everything else stays on quillon.xyz.
- Fetches `<manifest>.sig` and verifies the 128-hex Ed25519 signature over the EXACT bytes
  against a pinned key — sigil-* default to the SIGIL release key `150fb84d…6402`, others
  pass `pubkey_hex`. An HTML page where the manifest should be is reported as ABSENT.
- The auto-updater checks blake3 when a manifest carries no sha256, and no longer slices
  an empty digest (a panic).

### `fluxc serve`: the SPA fallback answers browser navigations only
- Fallback (`FLUX_SPA_FALLBACK=1`) now requires GET/HEAD and an `Accept` that lists
  `text/html` or `*/*`. A webhook POST or a JSON client on a missing route gets 404, not
  the landing page at 200 — four chronos step events went into that black hole on 09-09
  and `flux_webhook_list` counted 42 "live" receivers that were all the fallback answering.
- Measured: the public "200 text/html for a missing `.json`" on sigilgraph.org is q-flux's
  vhost, not fluxc — `:8459` already 404s those.

### `fluxc` dies quietly on a closed pipe
- Rust ignores SIGPIPE, so `fluxc verify-proof … | grep -q` ended in
  `panicked … failed printing to stdout: Broken pipe` (exit 101) and a release script read a
  VALID signature as "verify failed" (sigil-top v8.0.7). One-shot subcommands now restore
  `SIG_DFL`: exit 141, no backtrace (measured old 101 → new 141). Daemons (`serve`, `mcp`,
  `p2p-worker`, `dev`, `watch`) keep the ignore.

### `flux_combo` shows the load it ran under
- `LOAD 1m 54.2 / 48 cores ⚠ saturated — timings measure the queue, not the build`; also
  `load_1m`/`cores` in the `combo_complete` webhook. The "`--tests` evicts the cache" rule
  (2026-09-02) was derived from timings taken under a release build and was wrong.

## v0.41.0 — The layered core (2026-08-22)

The theme: the 16.4k-LOC `fluxc-core` god-crate is now a real layered stack, the
dev-loop's worst latency spike (a 28s cache-eviction walk) is gone, and the
release ceremony this ledger has documented in prose since v0.34.0 is now a
tool you can call instead of a checklist you can forget.

### fluxc-core split into a layered stack (65c42f15)
- `fluxc-util` (L0: `version`/`workspace_root`, `live_fluxc_path`, the serve
  event bus, `test_home`, dependency-inversion hooks) ← `fluxc-analytics`
  (predict/tune/heatmap/qspec/benchmark/xray) + `fluxc-webhooks`
  (webhook/inbound/ssrf/swarm) ← `fluxc-serve` (serve/router/stats/goals/
  portal). Core keeps lib, phase3, tdg, combo_v2, distributed, p2p_worker
  (~9k LOC) and depends only downward, so cluster edits never rebuild core.
  Compat re-exports keep `fluxc_core::version` / `live_fluxc_path` working.
  All 194 tests green, perfectly conserved across the split.

### flux_release_readiness — the ledger's own rule, made checkable (new)
- `docs/VERSION_LEDGER.md` has said since v0.34.0 that "a release = a commit
  that bumps the version + an annotated tag + a CHANGELOG entry — no tag
  without all three," and that rule has been broken before (v0.33.0 shipped
  a tag with neither, backfilled after the fact). `crates/fluxc-core/src/
  release_readiness.rs` (new) makes the same three checks — plus a
  VERSION_LEDGER Track B row and a clean release-file tree — a single
  callable fact instead of tribal knowledge, and additionally distinguishes
  a *stale* tag (exists, but HEAD has moved past it — the state this repo
  was in this session: v0.40.0 tagged, 11 commits ahead) from a genuinely
  untagged tree. Exposed as MCP tool `flux_release_readiness` and CLI
  `fluxc release-readiness` / `rel-ready`. 7 new pure-parse tests, no new
  dependencies added to `fluxc-core`.

### flux-cache — killed the per-store 51k-file eviction walk (b67fe05f)
- Every `RUSTC_WRAPPER` store re-stat-walked the whole shared cache tree
  (51k files / 33 GiB) because the disk-usage total was cached only in
  process-static memory, which a fresh per-unit wrapper process never has.
  Now persisted as a base total + an append-only delta log
  (`.disk-total-base` / `.disk-total-delta`), reconfirmed with a real walk
  before any eviction actually deletes something. Measured: `serve` edit
  loop 28-35s → 1.1-1.4s, `core` edit 53.4s → 2.0s. 24/24 flux-cache tests
  green (2 new).

### flux-p2p — three real fixes to the SIGIL mesh (e9c63bdb, cad58d35, 294f0bb3)
- Cortex-optimizer coupling (flux-cortex + flux-graph + flux-optimize, the
  ~40-crate AI-agent-registry stack) is now behind an opt-in
  `cortex-optimizer` feature instead of an unconditional dependency every
  networking-only consumer (sigil-node, sigil-top, sigil-net) paid for.
- Permanently-dead Delta/Gamma/Beta trimmed from `SIGIL_BOOTSTRAP_PEERS`
  (reproduced live: a fresh client redialed all three every ~4s forever,
  zero backoff); Epsilon is now the sole entry, and happysrv
  (159.195.108.96:9501, a real second dual-producing full node meshed
  since 2026-08-20) was added with its required `/p2p/<PeerId>` suffix.
- `entanglement_enabled` now actually gates routing end-to-end (previously
  set by callers but never consumed), and a real redundant-broadcast bug
  is fixed: the entangled-publish path called `gossipsub.publish()` once
  per qualifying peer instead of once per tick. 44/44 flux-p2p tests green.

### flux-db — optional live progress on `Database::open`'s WAL replay (506fcd9b)
- `Database::open_with_progress(path, on_progress)` (additive; `open()` is
  unchanged, delegates with a no-op callback). Fires roughly every 4 MiB
  during WAL replay so a caller opening a large archive (measured ~330
  MB/s) can show a real gauge instead of a static "still opening" message.

### flux-btc — Bitcoin accumulation brain + capitulation watcher (93c0fc42, e7ad7c78)
- New propose-only crate composing `flux-trade` (9 SIMD indicators + Kelly
  sizing) and `flux-market` (fear/greed + DCA + governor) into a single
  dip-strength score (0-100) + contrarian DCA multiple; MCP tools
  `flux_btc_analyze` / `_dca_plan` / `_indicators` / `_fear_greed`.
  `btc-watch` posts one signed daily line to Buzz #trading (dip strength +
  regime, a labeled-not-prophecy ETA band, a war-chest nudge); fires a
  loud alert on a strong dip or price within 10% of target. No order path
  exists in the binary — execute is always `false`. 5/5 + 7/7 tests green.

### Fixes
- `ai_debug`'s two tests raced on the shared `AI_LOG` static (both asserted
  on the log's last entry while running in parallel) — fixed by matching
  each test's own entry within a window instead of the tail (7e083a19).

### Research
- A same-day SIGIL narwhal-mempool novelty claim (erasure-coded batch
  dissemination as an "invented upgrade") was checked against the
  literature and corrected: Imitater (arXiv:2409.19286) already does the
  same shape ~11 months earlier. Published alongside Turbine/RaptorCast,
  Ethereum DAS, and Aptos's own documented counter-argument (7e895b50).

### Known reconciliation debt (deliberate, tracked — see the pattern already
noted for v0.34.0 in this ledger)
- `Cargo.lock` is not part of this release's commit: at bump time it carries
  a large, unrelated diff (the `alloy` Ethereum client + transitive deps)
  from another in-flight lane's WIP (a new `flux-dex-trader` crate). It
  syncs with that lane's own commit, same as the v0.34.0 precedent.

## v0.40.0 — Receipts everywhere: builds prove themselves (2026-08-08)

The theme: a green build is no longer a claim, it's a receipt. The builder
stamps its own tree, the workspace chat carries the proof, and a doctor
diagnoses the build loop's known lies in one command.

### flux-buzz — the human+agent workspace (new crate, 43845a5e…ef609a86)
- Buzz-style relay live at **buzz.quillon.xyz**: Ed25519-signed, blake3-addressed
  events in an append-only log; channels, web UI (dark), CLI (keygen/send/tail/
  git-post/rev-post), plain+TLS listeners, token-gated fluxc build-hook.
- q-flux vhost + TLS-ALPN-01 cert automation (seedhost blocks :80 at the edge;
  zero-downtime nginx ssl_preread splitter window under acme.sh cron).

### Self-stamped build receipts (revstamp.rs)
- Green `flux_combo` now computes the flux-rev content-address of the crate it
  proved — via the flux-rev LIBRARY, auto-genesis on first green,
  `snapshot_if_changed` so unchanged trees reuse HEAD — and ships it as
  `data.rev` in the `combo_complete` webhook. Verdict + content-address from
  one process; the Buzz relay posts it to #builds tagged `src=builder`.

### flux_buzz_* MCP tools (handlers/buzz.rs)
- `flux_buzz_post` / `flux_buzz_read` / `flux_buzz_channels`: every
  MCP-connected agent gets a persistent per-agent Ed25519 identity
  (`~/.flux-buzz/identity-<agent>.json`) and a native posting surface.

### The UNVERIFIED-combos mystery, solved (6c7692f7 + anchored_fluxc_cmd)
- Combo/test/quickcast/ult spawned `fluxc test|check` with the MCP server's
  INHERITED cwd; sessions launched outside the flux tree died in ~25ms
  ("could not find Cargo.toml") → 0 suites → UNVERIFIED for every crate.
  All spawns now route through `anchored_fluxc_cmd()` (workspace-anchored),
  with a regression test asserting the anchor.

### `fluxc doctor` (fluxc-core/src/doctor.rs)
- One-command triage for every banked slow-build incident: wrapper-path drift
  (fingerprint-universe split), dangling cache symlink + hit-rate counters,
  poisoned `.rustc_info.json`, MCP servers holding DELETED binaries, missing
  fast-linker config, workspace resolution. First run immediately caught two
  real stale-binary servers.

### Notes
- mold has been the workspace default linker since v0.28 (`.cargo/config.toml`)
  — the v0.40 plan's "linker switch" was already shipped; doctor now guards it.
- fluxc webhook SSRF guard refuses loopback receivers by design: point local
  receivers at their public vhost (e.g. https://buzz.quillon.xyz) instead.

## v0.39.0 — The honest-tooling release: the loop stops lying (2026-07-24)

Six days of hardening the trust chain between the developer and the build loop.
The theme: every place the tooling could silently mislead — stale binaries,
0/0-green combos, swallowed test args, incomplete cache fingerprints — now
either works or fails loud.

### The cache keeps its promises (c48e3fa9)
- **T3-revised dep-info fix**: cache hits now store + validated-restore the
  `.d` dep-info blob, so restored units leave COMPLETE fingerprints. This
  closed the depinfo-poison era: no-op `check -p sigil-top` fell from
  216–359s to **1.0s** on the 170-unit SIGIL tree; a 3-crate incremental
  closure builds in 8.9s. Measured 2026-07-22 — the flux way now beats raw
  cargo on the biggest workspace we have. Legacy cache entries without the
  blob self-heal (one MISS, re-stored complete).

### The combo can't lie (b5216de6, bed2ee3f, 519ba244, dcd33ebb)
- `flux_combo` reports **UNVERIFIED** when no test suite ran — the 0/0-green
  trap is dead.
- Root cause of the stale-server arc fixed: `live_fluxc_path()` resolves the
  rename-replaced "(deleted)" exe to the fresh on-disk binary; 18 bare fluxc
  spawns + flux-rev swept onto it; `cargo_cmd()` joins the shared wrapper
  fingerprint universe.

### fluxc test tells the truth (792272ec)
- `fluxc test -p X [FILTER] [--test TARGET] [-- --ignored …]` forwards ALL
  args verbatim to cargo test — filters and harness tails were silently
  dropped before (benches "ran" as "1 ignored").
- NEW **`fluxc test-bins -p X`** (alias `tb`): prints the exact fresh test
  executables from cargo's compiler-artifact JSON. Replaces the stale
  `ls -t target/debug/deps` mtime hunt.
- MCP `flux_test` gains `test_target` / `ignored` / `harness_args`.

### flux-db: background settle + sharded reads (0fbf2baf, f13ebf88, 7ede6172…)
- **v0.38 async-settle**: bulk compaction + WAL-cap auto-flush moved to
  background; **v0.38.1 WAL rewrite** so auto-flush can no longer storm.
- ShardedDb read/admin parity: `open_existing`, parallel `get_many` (one
  lock + one SST walk per batch), cross-shard `scan_prefix_recent`,
  `delete_range`, merge operator, TTL puts, cache stats.
- SHARDED-BLOCKSTORE prereqs: `iter_unordered` + offline migration tool.

### Also
- flux-lattice-guard completeness: honest proofs verify; full suite green (d0ff4e83).
- `flux_sigil_benchmark mode=live` — RULE-0 benchmark of the RUNNING sigil node (78c55280).
- `fluxc prune-report` external-reachability column kills cross-workspace false positives (ed98d611).
- flux-p2p: true Epsilon SIGIL peer-id restored + fast first-peer retry (e6f12763).

## v0.38.0 — The ladder release: everyday Rust compiles natively (2026-07-18)

Three days after v0.37, the compiler ladder climbed five rungs. fluxc's
MIR-direct Cranelift path now compiles the feature set most everyday Rust
is written in — every rung admitted by an end-to-end gate whose process
exit code IS the computed value. TWELVE enforced gates, all green:
36/25/16/22/20/22/7/25/21/10/7/14.

### Compiler ladder (rungs 7b–11)
- **Multi-impl dyn dispatch** (rung 7 part 3b): tagged defunctionalization —
  `dyn Trait` = (tag, payload…) flat tuple, calls = SwitchInt fan-out to the
  canonicalized impls. Two shapes through ONE call site prove runtime
  dispatch (gate: 16+6==22). Payload widths inferred from construction
  sites; unprovable shapes stay loud-at-link.
- **Closures** (rung 8): `{closure@..}` types pre-lex to deterministic flat
  names; bodies rename to `__closure_h__call` matching the canonicalized
  `Fn::call` sites — so closures THROUGH generic fns (`apply<F: Fn>`) reuse
  rung-7 machinery unchanged. Capture structs tuple-ize; drop glue → Goto;
  `bbN (cleanup)`/`resume` parse as unreachable unwind paths.
- **Heap collections** (rung 9): the flux runtime is born — a dependency-
  free C runtime embedded in fluxc, linked by `fluxc run`. Vec<i64> is an
  opaque i64 handle to a malloc-backed buffer (__flux_vec_*); the backend
  gained an extern-import path (uniform i64 ABI) for __flux_ shims.
- **String + iteration** (rung 10): String via the same handle pattern
  (char pushes); `for i in a..b` desugars Range::next to PURE MIR (no
  runtime, no hidden std body) with Option<i64> tuple-ized onto the data-
  enum convention; `for x in v` via a heap-handle iterator. Measured ABI
  lesson: Cranelift multi-value returns are NOT C-struct-compatible
  (objdump: rdx never read) — pair shims split into two single-return calls.
- **Iterator adapter chains** (rung 11): FUSION/deforestation —
  `v.into_iter().map(f).sum()` fuses into the loop it means (handle
  iterator + direct static closure call); the Map adapter never
  materializes. Guardrailed: unprovable chains die loud at link.

### Build/debug tooling
- `FLUX_MIR_DEBUG=1` dumps the LOWERED MIR (post-normalize/desugar) — the
  form the backend consumes; found three rung bugs.
- Verifier failures print Debug detail + the offending CLIF (Display was
  just "Verifier errors").
- 1-tuple `(i64,)` phantom-field fix (trailing comma made a spurious arg).

### FIP-0003 complete (write paths)
- Swarm tasks enter the TDG: claims edge task→crates inside the swarm
  lock; complete/release become Green/Red nodes (task_id as unit id). All
  three FIP write paths now live. Post-release sanity: warm `fluxc self`
  = 9.38s (≤12.4s invariant holds with tracer + module-tree keys active).

### Boundaries (stated, loud)
- Collections are i64-element only; drop leaks until exit (free shims
  ready); slice `.iter()`, filter/multi-adapter chains, non-capturing
  closures in chains = follow-on slices; unknown non-__flux callees still
  SKIP silently in the backend (flagged for hardening).

### Docs
- Whitepaper "Flux v0.37: The Incremental Release" (5pp), typeset via
  fluxc's own LaTeX path; published to fluxapp.xyz/downloads.

### Deployment notes
- No cache-key changes this release — warm builds carry over. Pre-v0.36
  binaries still cannot read v3 SSTs.


## v0.37.0 — The incremental release: run only what changed, prove what didn't (2026-07-17)

The FIP-0003 release. Builds and test runs stop rediscovering the world:
every fluxc invocation records what it did into a persistent task-dependency
graph, and the scheduler uses that graph to run only the dependency cone of
an edit — skipping, with proof, everything whose binaries are byte-identical
to a run that already passed. Plus rung 7 of the compiler ladder, a cache-
correctness fix every agent needs, and the 20 TB durability verdict.

### TDG — the task-dependency graph (FIP-0003, write + read sides)
- **Tracer** (`fluxc-core::tdg`, flux-db at `<cache>/tdg`): every build-family
  invocation records a node + TTL'd run stamp; the WRAPPER records every
  compiled unit with its real content-addressed cache_key, FIP-0002 dep
  identities, and dep edges (both directions). Wrapper writes go through a
  spool (tiny file per unit, parent batch-ingests) — zero flux-db contention
  from parallel rustc spawns, crash-safe, µs cost.
- **Crate scheduler** (`fluxc tdg baseline|plan|run`): BLAKE3 source keys per
  crate, key-equality diff, reverse-dep cone via flux-graph. Measured on the
  146-crate workspace: edit a leaf → cone 1; edit flux-cache → cone 45,
  101 skipped. Keys promote to proven-green ONLY after a green run.
- **Unit gate** (`fluxc tdg run --units`): probe `cargo test --no-run`, then
  skip crates whose test-binary key set hashes identically to last green.
  Merged per-package unit maps carry cargo-fresh units forward (partial-
  observation soundness). Proven: tests-only edit in a dep → dependents skip.
- **`flux_combo incremental:true`**: the unit gate in the daily driver —
  ⏭ INCREMENTAL SKIP card in ~40ms when the package's test binaries already
  passed, fail-open on any uncertainty, promotes only on green with >0 tests.
- **`fluxc tdg [N]`** report: nodes/edges/recent runs visible from day one.

### Compiler ladder — rung 7 complete (traits)
- Static, generic (monomorphization), and dyn dispatch all compile natively
  through MIR→Cranelift. Dyn = closed-world devirtualization: unique-impl
  calls resolve statically; multi-impl warns loudly and fails at link rather
  than mis-dispatch (real vtables = rung 7 part 3b).
- Enforced outcome gates in `mir-corpus/gates/` (static==36, generic==25,
  dyn==16) — exit code IS the computed value; the whole pipeline runs per gate.

### Cache correctness — the stale-rlib fix (ed253794) ⚠ ONE COLD REBUILD
- The unit cache key hashed only the ROOT source file: editing only a sibling
  module file left the key unchanged and restore could resurrect a stale rlib
  missing new symbols (observed live as ghost E0425s). The key now folds in a
  digest of the whole module tree (relative paths — cross-workspace stability
  preserved). Over-invalidates, never wrong-restores. Every multi-file unit's
  key changes once: first build after upgrading is cold.

### flux-db — hardening + the verdict
- Background (async) compaction: ingestion no longer freezes during merges;
  two async-compaction races fixed (SST vanishing mid-read).
- batch_put delegates to put_many (coalesced WAL for bulk callers).
- **20 TB ladder verdict (2026-07-17): PASS.** 1 TB → 20,000/20,000; 5 TB →
  20,000/20,000; 20 TB → 2.414 billion records, 40,001/40,001 sampled keys
  present (100.00%), flat ~6 GB RSS over 12 days of continuous ingest.
  Evidence archived at chronos-v035/EVIDENCE/.

### Rescued + shipped surface (deployed since ~06-28, committed 07-17)
- 14 `flux_sigil_wallet_*` MCP tools (ed25519 signing), the v0.32 native
  onboarding tools (flux_mcp_status/flux_mcp_register), local-node swarm
  probe, flux-context Task 4 model dispatch (router → flux-moe endpoints).

### Installer / distribution (2026-07-12)
- fluxapp.xyz is the canonical domain; setup-flux.sh verifies the MCP
  handshake end-to-end before claiming success; flux-src.tar.gz bundles the
  sigil sibling tree (path deps); prebuilt refreshed per release — THIS one.

### Deployment notes
- Cache keys flip once (see above). Pre-v0.36 binaries still cannot read v3
  SSTs. `fluxc self-update` pulls this release's musl build.

## v0.36.0 — Durable storage + fleet-warm builds (2026-07-03)

The release the chronos TB-scale campaign forced. flux-db went from "105 unit
tests green" to proven-correct at 1 TB+ with terabytes of adversarial data
thrown at it; the build system extended the 12.4s warm loop across the whole
agent fleet.

### flux-db — correctness at scale (found + fixed by chronos storage testing)
- **SST body length is u64 (format v3)**: v2 framed it as u32, so any SST body
  >= 4 GiB wrapped mod 2^32 -> reader saw a prefix -> footer parse failed
  silently -> gets returned None and compaction merged "empty" inputs then
  DELETED them. Measured: 1.06 TB written -> 4 GB on disk, 0.02% readable.
  Reader **wrap-recovery** restores existing v2 SSTs (baseline 15.9% -> 100.00%,
  wal1g 1.08% -> 100.00%, ~52 GB recovered with zero rewrite).
- **Streaming k-way merge compaction** (BinaryHeap over per-SST cursors, ~1 GiB
  output parts) + **file-backed block reads** (footer/fence-index/4 KiB block
  preads, no whole-body caching): writer RSS held flat at 2.1 GiB through an
  86 GB merge; the store now ingests 1 TB+ at ~82 MB/s with a flat memory curve
  (was OOM-killed at 43 GB / 58.8 GB RSS before).
- **Compaction data-loss guard**: header key_count is authoritative — any
  parse-count mismatch aborts the pass and keeps every input on disk.
- **Crash durability**: crash-epoch SST sequence seeding (kill -9 no longer
  renames over prior epochs), atomic tmp+fsync+rename for flush and compaction,
  env-tunable WAL quarantine cap (default 4 GiB, was a 256 MiB data set-aside).
  kill -9 chaos: 60.85% -> **100.00% presence**.
- **Read ordering fix**: newest-first across levels + bottom-only tombstone drop
  (no more stale reads after update-post-compaction). flux-db 110/110.

### Build system — fleet-warm
- **Shared cache dir**: cache lives at `$HOME/.flux/cache` (`FLUX_CACHE_DIR`
  override) and survives `rm -rf target`; cold target-dir builds now get restore
  HITs. Eviction wired (`FLUX_CACHE_DISK_CAP`, default 50 GiB). Dropped
  `-C incremental=<dir>` / `--diagnostic-width` from the cache key (residual
  instability).
- **Canonical wrapper path** (`FLUX_WRAPPER_PATH`): a fleet sharing one wrapper
  path shares one cargo fingerprint universe — warm builds ACROSS agents and
  checkouts, not just within one binary.
- **rust-toolchain.toml** (1.93.1): declarative FIP-0001 frontend pin.
- Killed the recurring jq/stdin build poison at its source (fluxc build-family
  nulls fd0 before spawning cargo).

### Frontend / contract (FIP-0001 groundwork)
- **MIR-drift CI** over the pinned mir-corpus (10 enforced `.mir.expected`
  baselines, now incl. static/generic/dyn trait dispatch for rung 7).
- **`Frontend` trait** seam (default impl wraps `parse_mir`) + `docs/IR_SPEC.md`
  frozen IR_VERSION=3 contract.
- **`parse_mir` IR cache**: BLAKE3(mir_text) -> lowered IR, transparent to
  `fluxc run` (second run skips parsing, e2e values unchanged).

### Workspace / tooling
- **`default-members`** = 60 load-bearing crates (of 143); bare builds skip the
  83 experimental crates.
- **`fluxc prune-report`** (semantic dependency elimination, report-only):
  83 unreachable crates / 61,921 LOC catalogued for archive review.
- **`fluxc setup|pilot`** onboarding, `flux_db_open_probe`, `chronos_verify`.

### Design (v0.37 groundwork, review requested)
- `docs/fips/FIP-0003-tdg-persistence.md` (task-dependency graph in flux-db for
  incremental swarm rebuilds), `docs/LADDER_RUNG_TRAITS.md` (rung 7 plan).

### Deployment note
- Binaries older than v0.36 cannot read v3 SSTs — upgrade fluxc/sigil-node
  builds before new SSTs are written at scale.


## v0.35.0 — The fast-build release: one wrapper identity, cache restore on (2026-07-02)

The 12-second era restored — and made structural. Warm `fluxc self` measured at **12.4s**
(0.8s CPU); warm alternation across build/check/test/combo 0.3–10s.

### Fixed
- **The build-speed regression** (v0.20 built warm in ~12s, lately 2+ minutes): cargo hashes
  `RUSTC_WRAPPER` into every unit fingerprint, and fluxc entry points disagreed — test/self/MCP
  spawned cargo WITH the wrapper, build/check/quick/run WITHOUT (gated on `--provenance`).
  Every alternation flipped the entire workspace fingerprint (~193s rebuild measured, each way)
  plus ~27 autocfg build-script re-runs. Fix: `apply_wrapper_env()` — one canonical cargo
  environment on every spawn. RULE: never add a cargo spawn without it.
- `fluxc test` package resolution honors `--package`.

### Changed
- **Cache restore is ON by default** (`FLUX_CACHE_RESTORE=0` opts out), guard-hardened after a
  24-agent adversarial review: the closure-consistency sidecar is now REQUIRED for dep-carrying
  units (missing sidecar = miss), and the proposed name-bridging was REJECTED (it laundered
  wrong-metadata-hash blobs into expected names — the historical ICE class) — a name mismatch
  stays a miss. Invariant preserved: an unverifiable entry can never break a build.
- Self-build/build cache counters read the file-based per-unit events (wrapper subprocesses
  never updated the parent's atomics — the permanently-dead 0/N readout).

### Added
- `fluxc setup | pilot | first-run` native onboarding + `fluxc self-update` (prebuilt fetch).
- `docs/VERSION_LEDGER.md`: release-provenance section — every release records its recomputable
  flux-rev identity in-tree.

### Diagnostics worth knowing
- `FLUXCACHE …` lines on a no-op build are cargo REPLAYING CACHED STDERR from old traced
  builds, not live wrapper calls.
- Long-running `fluxc mcp`/`serve` processes hold the pre-rebuild binary — restart them.

### Deferred to next cycle
- FIP-0002 Phase 2 remainder (shared cache dir surviving `rm -rf target`, eviction defaults),
  FIP-0001 groundwork (MIR-drift CI, `Frontend` trait, IR spec doc), workspace default-members
  prune, canonical wrapper path + `rust-toolchain.toml` pins (fleet-wide fingerprint stability).


## v0.34.0 — The type-complexity ladder: enums, generics, named consts (2026-07-01)

Ladder rungs 4–6 land together with the multi-aggregate parameter fixes — tuple/struct/enum
aggregates now construct → pass → bind → return end-to-end through the native backend.

### Added
- **Data-carrying enums end-to-end** (rung 4 pt 2): construction keeps variant path + payload args;
  payload extraction uses the `_N|Variant|K` downcast-projection encoding (raw payload index — the
  backend computes the real field offset from the enum layout). C-like enums with explicit/running
  discriminants.
- **Generics via monomorphization** (rung 5): turbofish call sites (`id::<i64>`) clone the generic
  template per distinct instantiation (`id$i64`), substitute type params, rewrite call sites, drop
  unused templates. Programs without turbofish are provably unchanged (early-out).
- **Named integer consts** (rung 6): `const HALVING_INTERVAL: u64 = 2_100_000` resolves at MIR level
  with **width-tagged substitution** (`2100000_u64`) so the backend picks the right Cranelift type,
  not i64 — found dogfooding sigil-emission::block_reward.
- structs/enums are now parsed from source and wired into the MIR-direct path (phase3), instead of
  empty placeholder tables.
- mir-corpus: `data_enum` / `data_enum2` / `nested_enum` fixtures + pinned-rustc (1.93.1)
  `.mir.expected` baselines (FIP-0001 frozen-IR groundwork).

### Fixed
- **Multi-aggregate parameter binding** (the 701 bug): `bind_param_flat` keyed `tuple_vars` by the
  global param cursor instead of a per-local flat-leaf index, so every aggregate param after the
  first silently bound to zero. Per-local leaf counter + `walk_to_field` path-type resolution.
  Proof: `fn second(p: Point, q: Point) -> i64 { q.x }` objdumps `xor rax,rax` → `mov rdx,rax`.
- **MIR param parser**: the param-list close-paren is now matched by `()` nesting depth and params
  split on top-level commas only — inline tuple-typed params (`fn f(a: (i64,i64), b: (i64,i64))`)
  previously truncated at the tuple's inner paren/comma into a mangled type + phantom param. This
  also resolves the downstream caller-side CLIF verifier errors on multi-aggregate call sites.
- flux-frontend unit tests updated to the current encodings (`_N|Variant|K`, normalized copy-strip);
  suite green 16/16 (was 14/16).

### Verified
- e2e via `fluxc run`: `pick((1,2),(3,4))` → exit 34 (correct; 0 if b unbound, 12 if a misused).
- flux-backend 43/43 · flux-frontend 16/16 (`flux_combo`, 6.0s) · objdump-verified SysV arg binding.

### Notes
- `Cargo.lock` intentionally not committed this release — the working-tree lock carries deps from
  in-flight WIP outside this cut (flux-context); it rides with its owner's commit.
- See `docs/VERSION_LEDGER.md` (new) for how the version tracks reconcile.


## v0.33.0 — Cache: drop volatile -L from the cache key (2026-06-25)

(Backfilled entry — v0.33.0 was tagged without a changelog entry.)

### Fixed
- **The 0% cache-hit root cause**: the volatile `-L` path was part of the cache key, so no key ever
  matched across builds. Dropping it took measured hits from 0% → ~40% (within-build/predicted).
  One of several layered cache bugs — see FIP-0002 for the full determinism story (restore stayed
  gated behind `FLUX_CACHE_RESTORE=1` in this release).
- jq-stdin-poison build fix: quarantine stray stdin reaching cargo's rustc target-probe.


## v0.32.0 — Real call signatures: aggregate-returning calls (2026-06-25)

### Added
- **Call-site multi-result destructuring**: a function returning a tuple (multi-value return signature) can now be called and its result destructured — the caller distributes each return value into the destination's scalar-replaced fields (previously only `inst_results[0]` was bound). Completes the aggregate-by-value call story.

### Notes
- Known/internal calls already use their real declared signatures (via `func_sigs`); external calls remain conservatively arity-guessed `i64->i64` (guessing external sigs is link-but-crash territory).
- Enums (`SetDiscriminant` + downcast) are the next milestone.


## v0.31.0 — Aggregates: tuples & structs (2026-06-25)

The native Phase-3 path now compiles flat tuples and structs — the first "real programs" milestone.

### Added
- **Structs** as named tuples: `P { x, y }` construction + `p.x`/`p.y` field access, scalar-replaced into per-field Cranelift Variables via a struct-layout table built from the source's struct defs (`unit.structs`, parsed but never read until now). Field access reuses the tuple `_N.M` projection path.
- **Aggregate-by-value return ABI**: tuple-returning functions emit a multi-value return signature (one AbiParam per field).
- Routing: `has_structs` joins `has_tuples` in selecting the MIR-direct path; `parse_rhs` learns the `Name { field: val }` struct-construction rvalue.

### Notes
- Tuples (construct/read/multi-field/arithmetic) already worked via the MIR-direct path (verified live: `(10,20).0+.1`=30, 3-tuples, sum-of-squares); this release adds structs + the aggregate-return ABI and locks both with tests.
- Scope: flat (single-level) aggregates of scalar fields. Nested aggregates, enums, and struct-by-value returns are follow-ups (enums -> 0.32).


## v0.30.0 — Scalar Completeness (2026-06-25)

Native Phase-3 backend now compiles **any program built from Rust's scalar primitives** — every integer width, both signs, unary operators, and numeric casts — correctly and verifier-clean.

### Added
- **Integer width correctness**: constants/results coerced to their declared width (i8/i16/i32/i64) via sextend/ireduce; a `coerce_int_width`/`unify_int_width` seam threads declared types through the value helpers so non-i64 arithmetic/comparison no longer mismatches widths.
- **Signedness**: u32/u64 select unsigned ops (udiv/urem/ushr + unsigned compares); signed types keep sdiv/srem/sshr + signed compares.
- **Unary operators**: `-x` (ineg/fneg) and `!x` (bnot for ints, low-bit flip for bools).
- **Numeric casts** (`as`): int widen/narrow (sextend/ireduce), int↔float (fcvt_from_sint / fcvt_to_sint_sat), f32↔f64 (fpromote/fdemote).

### Verified
- 30 verifier-backed unit tests (object emission via define_function) incl. i64/float non-regression controls; end-to-end on epsilon's rustc 1.93 via `fluxc run`.

### Notes
- Unsigned widening / int→float use signed conversions by default (correct for the common signed case; full unsigned-conversion refinement is a follow-up). The IR distinguishes u32/u64 (not u8/u16/usize) for signedness.


## v0.29.0 — Numeric & Bitwise Codegen (2026-06-25)

Native Phase-3 backend (`flux-backend`) now compiles the full set of scalar **binary** operators correctly and verifier-clean.

### Added
- **Float arithmetic & comparison** (`f64`/`f32`): `+ - * /` and `== != < > <= >=` emit `fadd/fsub/fmul/fdiv` + `fcmp` (previously emitted integer ops on float bit patterns → CLIF verifier rejection). MIR float literals parsed in both forms (`0f64`, `1.5f64`), threaded through the MIR-direct and Expr codegen paths.
- **New operators**: modulo `%` (`srem`), bitwise XOR `^` (`bxor`), shifts `<<` `>>` (`ishl`/`sshr`).

### Fixed
- **Bitwise `&` / `|` compiled to addition** — `syn::BinOp::BitAnd`/`BitOr` fell through to `BinOp::Add`; now map to `band`/`bor`.
- **Division was unsigned** (`udiv`) despite signed comparisons — now `sdiv`.

### Verified
- 13 verifier-backed unit tests (object emission via `define_function`) + a negative control proving the bug was real; end-to-end on epsilon's rustc 1.93 via `fluxc run` (`%`→2, `&`→8, `^`→6, `<<`→16, signed `-18/4`→-4, float loop→7).


## v0.6.0 — Self-Hosting Compiler (2026-05-27)
**Commit:** `cdc96b3` · 1054 files · 1132+ / 424-

### New Crates (3)
- `flux-p2p`: DAGKnight consensus + SAP/X-Algo scoring + libp2p swarm (dagknight.rs 501L, sap.rs 292L, x_algo.rs 317L, swarm.rs 232L)
- `flux-mempool`: Narwhal-inspired instant confirm mempool (<50ms receipts, 32-byte QuickVerify, fee-priority ordering)
- `flux-search`: BLAKE3-native TF-IDF search engine with PageRank + SAP-boosted ranking (lib.rs 511L, pagerank.rs 264L, ranking.rs 255L, benches.rs 125L, updater.rs 416L)
- `flux-science`: Quantum gravity + black holes + inflation (6 modules, 19/19 tests)

### Enhanced Crates (1)
- `fluxc`: Added serve module (embedded HTTP+SSE), MCP server (5 tools), stats tracking, supercluster mode, --release/--rust-only/--frontend-only flags

### Dashboard
- 8 tabs: Overview, Wallet (OAuth2), Autopilot, Bitcoin (Binance), DCA, Git, QuillonOS, Benchmarks
- Particle animation system (canvas-based, 60fps)
- Toast notification system (AI/build/pay/DCA/git events)
- Priority sliders with P0-P3 classification + score estimator
- Tempo autopilot with progress bars + timeline
- Agentic Money AI Cursor (agentic_cursor.html)

### Benchmarks (real, measured)
| Benchmark | Result |
|-----------|--------|
| flux-search: Index 1K docs | 17ms (58.8 docs/ms) |
| flux-search: Query 1K | 2ms |
| flux-search: Index 10K docs | 291ms (34.4 docs/ms) |
| flux-search: Query 10K | 26ms |
| flux-search: Cached | 0ms |
| PageRank 100 nodes | 0ms |
| fluxc self-hosting | 0.52s incremental |
| flux-science tests | 19/19 pass |
| Cold→Warm speedup | 6.4× |

### Infrastructure
- `flux_sse_bridge.py` v3: Real data bridge with auto stats writer (systemd service)
- `DASHBOARD_CHECKLIST.md`: 47-point feature preservation checklist
- `FLUX_NEXT_VERSIONS.md`: Danish roadmap v0.5.0→v1.0.0
- `FLUX_ROADMAP.md`: English roadmap with benchmarks
- `flux-foundation-whitepaper.tex`: LaTeX academic paper
- Git repo: Private, local (2 commits, master branch)
- Backup: `/home/storage/project-flux-20260527-042600.tar.gz` (364 MB)

---

## v0.4.0 — Initial Prototype (2026-05-27)
**Commit:** `49e5fd7` · Initial commit

### Crates (8)
- fluxc, flux-driver, flux-cache, flux-db, flux-gpu, flux-zk, flux-gui

### Features
- DAGKnight consensus protocol implementation
- SAP scoring (5-factor weighted model)
- X-Algo cross-scoring (5 dimensions)
- Instant confirm mempool design
- Quantum science engine (Schwarzschild, Hawking, inflation)
