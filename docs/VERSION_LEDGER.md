# Flux Version Ledger — the one place the tracks reconcile

> Problem this solves: Flux has shipped under **three parallel numbering tracks** (platform drops,
> the compiler ladder, and a planned hardening release), plus separate SIGIL tags and an MCP server
> version string. The numbers do not reconcile into one line by themselves. This ledger records what
> each number IS, and fixes the rule going forward. Update this file in the same commit as any
> version bump or tag.

## The rule going forward (binding from v0.34.0)

1. **One version line**: the workspace `Cargo.toml` `version` is the single source of truth. A
   release = a commit that bumps it + an annotated tag `vX.Y.0` on that commit + a CHANGELOG entry.
   No tag without all three (v0.33.0 was tagged without bump or changelog — backfilled, not repeated).
2. **Next release is 0.35.0.** The planned hardening release keeps its documented target number
   **0.36.x** (`docs/RELEASE_0.36.1_PLAN.md`) and lands after 0.35 — its plan predates the ladder
   numbering and jumping to it directly would orphan 0.35.
3. **SIGIL tags** (`sigil-vX.Y.Z`) stay a separate prefixed track — they version the chain, not the
   compiler.
4. The MCP server version string reports the workspace version of the **binary actually running**;
   it lags the tree until `fluxc` is rebuilt. Do not read it as "latest release."

## Track A — Platform / product drops (RELEASES.md)

| Version | Date | What |
|---|---|---|
| v0.26.0 | 2026-06 | (last pre-drop platform tag) |
| v0.27.0 "Midnight Sun" | 2026-06-08 | Surprise drop: SyncProgress, SQIsign, Agora, Cortex. "Not on the roadmap. Already running." |
| v0.28.0 | 2026-06 | Platform state documented in FLUX-MASTER-OVERVIEW (rustc-wrapping self-hosting build platform) |

## Track B — The compiler ladder (fluxc releases, this tree's tags)

| Tag | Date | Theme |
|---|---|---|
| v0.29.0 | 2026-06-24 | Float + bitwise codegen |
| v0.30.0 | 2026-06-25 | Scalar completeness (all int widths/signs, unary, casts) |
| v0.31.0 | 2026-06-25 | Flat aggregates: tuples + structs, aggregate-return ABI |
| v0.32.0 | 2026-06-25 | Real call signatures; aggregate-returning calls |
| v0.33.0 | 2026-06-25 | Cache `-L` key fix (tag only; changelog + bump backfilled in 0.34.0) |
| v0.34.0 | 2026-07-01 | Ladder rungs 4–6: data enums, generics/monomorphization, named consts + multi-aggregate param fixes |
| v0.35.0 | 2026-07-02 | The fast-build release: one wrapper identity (12.4s self restored), cache restore ON guard-hardened |
| v0.36.0 | 2026-07-03 | Durable storage (flux-db v3 SSTs, streaming merge, 1 TB+ proven) + fleet-warm builds (canonical wrapper path, toolchain pin) |
| v0.37.0 | 2026-07-17 | The incremental release: FIP-0003 TDG (tracer + wrapper spool + crate/unit scheduler + flux_combo incremental), ladder rung 7 (traits, gates 36/25/16), module-tree cache-key fix (⚠ one cold rebuild), async compaction, 20 TB ladder PASS (40,001/40,001) |
| v0.38.0 | 2026-07-18 | The ladder release: rungs 7b–11 (tagged dyn, closures, heap Vec/String via the flux runtime, range/vec for-loops, iterator fusion) — 12 outcome gates green; FIP-0003 write paths complete (swarm); FLUX_MIR_DEBUG; verbose verifier errors |
| v0.41.0 | 2026-08-22 | The layered core: fluxc-core split into a real layered stack (fluxc-util/analytics/webhooks/serve), flux-cache's 51k-file eviction walk killed (28s→1-2s edit loop), 3 real flux-p2p/SIGIL-mesh fixes, flux_release_readiness (this ledger's own 3-part rule, now machine-checkable), flux-btc accumulation brain |
| v0.42.0 | 2026-10-23 | The signed release: Ed25519-signed manifests (key e9b6aece…), self-update + auto-update install only a verified manifest, one channel for both download roots, setup-flux.sh verifies before installing · built by fluxc itself (stage 1 old→new, stage 2 new→musl) · flux-rev `full:c1faf2a57ab5aac935295229ab46ee2a7759d0ecd872a085cb9d590527f50e09` |
| v0.43.0 | 2026-11-15 | The PRINCE2 release: `control::prince2` + `flux-roadmap` (stages, tolerances → exceptions, 30-day benefit check, done-checks, highlight report; first board ROADMAP-PRINCE2.json), `flux_sigil_kgauge` names the node's chain, v0.42.0 merged into the main line · built by fluxc itself (stage 1 old→new, stage 2 new→musl) · flux-rev tree `c4e25e8a249328fb7524e94af8c78a5ec30400f07bd96e9c6b4b838897aad25b` (content id; recompute below) |
| v0.44.0 | 2026-11-18 | The CODATA release: NIST CODATA 2018 + 2022 embedded and BLAKE3-pinned, `flux_science::electromagnetism` (EM block from 4 inputs via SI 2019) + `antimatter_gravity` (ALPHA-g / BASE / GBAR from CODATA 2022, one summary for paper and MCP), MCP tools `flux_science_codata` + `flux_science_antimatter_gravity`, constants.rs checked against the table, fluxc-core drops an unused flux-science dependency · built by fluxc itself (stage 1 old→new, stage 2 new→musl) · flux-rev tree `6615fd902a01d6269bcb807a5f5de5bc1606263bc54cf178b096a686353018b6` (content id; recompute below) |
| v0.45.0 | 2026-12-08 | Editions: the free edition builds at full speed for a machine's first 7 days, then at most 8 jobs per build; a Flux Certified certificate (Ed25519, key pinned in the program) lifts the limit; `fluxc license` + `fluxc panel`; plus flux-moe model instructions and stream fixes, flux-legacy referee/supply/producers ward, flux-swarm-secret PQ envelope, flux-soneium Polygon commands · built by fluxc itself (stage 1 old→new, stage 2 new→musl) · flux-rev tree `6923a2f1d43f83c2de4d153fd899175214d7fc4ff5a8cf696d1f099ea1cc82cb` (content id; recompute below) |
| v0.46.0 | 2026-12-10 | The read-along: a build told in plain words with pictures in the terminal, errors explained in everyday language, `fluxc story` + `fluxc draw`; all of it for Flux Certified and the first 7 days, one show a day in the free edition; `fluxc panel` closed until the Control Panel is finished · built by fluxc itself (stage 1 old→new, stage 2 new→musl) · flux-rev tree `b8520ff33a1b46e69672e1a751a08bf67b487f5d1b419888e3f1f4efcdd4f7e0` (content id; recompute below) |
| v0.46.1 | 2026-12-15 | Two repairs: `verify-proof` shows the signer, refuses an unsigned receipt and takes `--signer`; `build --distributed` has no built-in servers and refuses a server whose key changed · built by fluxc itself (stage 1 old→new, stage 2 new→musl) · flux-rev tree `4e07cce9150682296a1d4876a5f06875f014abb264e83ea37840077ccb88fca8` (content id; recompute below) |
| v0.46.2 | 2026-12-16 | The memory limit fits the computer: laptops and Macs build, a server with a node keeps 12 and 20 GB · built by fluxc itself (stage 1 old→new, stage 2 new→musl) · flux-rev tree `da5a50eb4a0ac02d4e13ff64e53b70b15d457087590f605c85498edd530101a6` (content id; recompute below) |
| v0.46.3 | 2026-12-16 | The hints after a build tell the truth: programs made again after a clean, and rebuilds that follow an edit, are no longer blamed on the settings · built by fluxc itself (stage 1 old→new, stage 2 new→musl) · flux-rev tree `c09f62bce0a833c129f022c6b87b97733a587f1c29acec3da5ca83b42fea9ae9` (content id; recompute below) |
| v0.46.4 | 2026-12-21 | Correctness: a library that embeds a file (include_str!, include_bytes!, #[path], include!) is built again when only that file changed; a twelve-way truth test guards every release · built by fluxc itself (stage 1 old→new, stage 2 new→musl) · flux-rev tree `48bae25bd49f977f34fa574e9497e77445ad6907e1c4557b9fe69cbc3fd1e2fb` (content id; recompute below) |
| v0.40.0 | `full:86cf82a6ac1a2de4e0129e66e9d5321eeb7d0a3c3a63b57955dca87f6ea87fca` | head (parent of v0.39 chain) |
| v0.39.0 | 2026-07-24 | The honest-tooling release: dep-info cache fix (no-op sigil check 216s→1.0s), flux_combo UNVERIFIED verdict + live_fluxc_path stale-server fix, fluxc test verbatim arg forwarding + test-bins, flux-db async-settle/WAL rewrite + ShardedDb parity |

## Track C — Planned / future

| Number | Status | What |
|---|---|---|
| 0.36.0 | next | FIP-0002 Phase 2 remainder (shared cache dir + eviction), FIP-0001 groundwork (MIR-drift CI, `Frontend` trait, IR spec), default-members prune, canonical wrapper path, toolchain pins |
| 0.36.x | planned (2026-06-10 plan, held) | Security-hardened Flux (SEC-001..022), flux-db ≤2s cold-open, SIGIL sync hardening, musl-static deploy — `docs/RELEASE_0.36.1_PLAN.md` |
| Phase H | horizon | SIGIL DEX swap engine, yield-farming agent, sigil-vm (RELEASES.md) |

## Strategic frame (what governs the roadmap)

- **FIP-0001** (ACCEPTED 2026-06-26): fluxc = MIR-consuming Cranelift codegen + toolchain on a
  version-pinned `rustc --emit=mir` (1.93.1) contracted frontend. Native frontend (Option A) is the
  north star, gated on the self-host trigger; until then frontend work is deferred.
- **FIP-0002**: cache strategy. Phase 1 done (build-safe, populate-only default). Phase 2 = stable
  `--extern` identity → full-closure hits → re-enable restore by default.

## Release provenance (flux-rev)

Every release cut records its BLAKE3 content-address here AND in the release commit
message. Verify any of them by re-running `flux-rev snapshot .` on the tagged tree and
comparing — the identity is recomputable, not asserted.

| Release | flux-rev identity | Chain position |
|---|---|---|
| v0.41.0 | `full:c13d480a79df53ce623a790e90fe1c815479da7efd061df7fad91af5e20a9de0` | head (parent `53bd930509b63646`, grandparent `86cf82a6ac1a2de4` = v0.40.0's stamp) |
| v0.39.0 | `full:43a5d16f016c36ce6f37c869e628ffcebe6dd3cb628e4f35ff02b72202772d85` | head (parent `059a51e2a7299c43`) |
| v0.38.0 | `full:059a51e2a7299c43bafef9dfb591a1a0e1e7b9767fc1d58c8a2a004224e08c75` | parent chain |
| v0.37.0 | `full:9c924bd287449b7bee9fbb32f1f0918b1460f0be1ccbbd5285e22c411ab99966` | parent chain (parent `bf2273ea2797600b`) |
| v0.36.0 | `full:91fa768cbdb94798c0862304845a475662e4838dffa6a65dc59be676160a6b56` | parent-of-v0.37 chain (parent `3ae7de2045ac658e`) |
| v0.35.0 | `full:3ae7de2045ac658e995a03119b31031dab3c5969d70d54c16cda92dfcff58d4e` | head (parent `6f2eaff4e1536478`) |
| v0.34.0 | `full:6f2eaff4e1536478ce99a5d2f21deaacb9d7b4ec352738be9c0277e7a431bfa3` | parent `d40667bf1c40658d`, genesis `c370dc321e0caa4a` |
| v0.29.0--v0.33.0 | pre-ledger -- tagged before the stamp-every-release rule; not retro-stamped | --- |

## Known reconciliation debts (deliberate, tracked)

- `Cargo.lock` was not committed with v0.34.0 (it carries deps from in-flight flux-context WIP owned
  by another lane); it syncs with that owner's commit.
- Same pattern repeats at v0.41.0: `Cargo.lock` carries an unrelated `alloy` (Ethereum client)
  dependency diff from an in-flight `flux-dex-trader` lane; not committed with this release, syncs
  with that lane's own commit. `flux_release_readiness` (new in v0.41.0) flags this honestly as a
  dirty release file rather than silently ignoring it — the debt is accepted deliberately per this
  entry, not because the tool failed to notice.
- The Track A ↔ Track B relationship pre-0.29 is narrative, not linear — the ladder took over the
  number line at 0.29. Do not try to back-interpolate.
- A working-tree cache change (restore-on-by-default flip in `fluxc-core/src/lib.rs` + flux-driver
  name-bridging) exists UNCOMMITTED and unowned as of 2026-07-01 — it is FIP-0002 Phase-2 material
  and must be claimed, verified against the ICE history, and committed by its owner before any tag
  includes it.
