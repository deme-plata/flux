// flux-p2p — libp2p-rust with DAGKnight native support
//
// Architecture:
//   NetworkManager → tokio task (FluxSwarmManager) → libp2p Swarm
//   DAGKnight      → Round-based DAG consensus, implicit voting, VDF leader
//   SAP            → Score-Adjusted Priority — vertex & peer scoring
//   X-Algo         → Cross-algorithm multi-dimensional scoring
//   Entanglement   → QtFT linking-number + Bloom routing
//
// Integrates with Quillon Graph's existing libp2p mesh.
// Topics: /qnk/mainnet-genesis/blocks, /flux/1/compile-*, /dagknight/1/*

pub mod dagknight;
pub mod sap;
pub mod x_algo;
pub mod entanglement;
pub mod swarm;
#[cfg(feature = "cortex-optimizer")]
pub mod cortex_optimizer;
/// Content-addressed block backfill protocol (flux-sync over the gossip mesh).
/// The reusable version of what sigil-top wired inline — any flux-p2p consumer
/// gets verify-don't-trust history backfill, not just live gossip.
pub mod backfill;

use std::sync::Arc;
use parking_lot::RwLock;
use tokio::sync::mpsc;
use libp2p::futures::StreamExt;

use swarm::{FluxSwarmManager, FluxSwarmConfig, TransportMode, PeerInfo};

/// Re-export of the event types pushed to the application by the swarm loop.
/// Consume via [`NetworkManager::drain_events`].
pub use swarm::SwarmAppEvent;

/// Re-export SIGIL block topic helpers for sigil-top integration.
#[allow(deprecated)]
pub use swarm::{sigil_topic, SIGIL_G0_BLOCKS_TOPIC, COMBO_AFFINITY_TOPIC};

/// Re-export so callers (e.g. sigil-node's peer-affinity tracking) can name
/// the type `connected_peers()`/`GossipsubMessage::from` already hand them,
/// without taking on a redundant direct `libp2p` dependency of their own.
pub use libp2p::PeerId;

/// Default bootstrap peers — always configured for out-of-the-box P2P.
/// Epsilon (89.149.241.126) is the core mesh; Delta is gone (its address has a new owner since 2026-12-06).
pub const DEFAULT_BOOTSTRAP_PEERS: &[(&str, &str)] = &[
    ("epsilon","/ip4/89.149.241.126/tcp/9003"),
];

/// SIGIL g0 testnet bootstrap peers — port 9501 is the sigil-node P2P port.
/// Use these when connecting to the SIGIL block mesh for sync.
///
/// ⚠️ Each multiaddr MUST carry the node's `/p2p/<PeerId>` suffix. A bare
/// `/ip4/.../tcp/9501` opens a transport connection but libp2p/Kademlia can't
/// register the peer without its PeerId, so `peer_count` stays 0, the
/// peer-gated backfill never starts, and sync sits at ~0 blk/s (root-caused
/// 2026-06-09). Epsilon's id pulled live from `journalctl -u sigil-node`.
// 2026-08-15: Delta/Gamma/Beta trimmed. CLAUDE.md confirms all three
// permanently gone (Gamma confirmed dead 2026-08-14; Beta decommissioned
// 2026-07-02; Delta separately down with no confirmed return) — Epsilon is
// the fleet's only live SIGIL node. Kept them dialed for a real reproduction
// of Viktor's "sigil-top stuck at mesh 0 peers" report (2026-08-15): a
// fresh client redials all three, forever, every ~4s, with zero backoff —
// `[mesh] ✗DIAL-FAIL … Connection timed out (os error 110)` for the same
// three dead ids on every single retry pass, for the life of the process.
// That's real, measured waste (three doomed connection attempts every
// cycle) even though it did NOT block the one live connection to Epsilon
// in this session's repro (peers went 0→1 within ~2s). Trimmed per
// CLAUDE.md's own standing suggestion: "trims/warnings there would save a
// future session (or a real user) from staring at '0 peers' with no
// explanation." If any of the three ever comes back, re-add its line here
// with a note of when/how it was confirmed live again — don't just restore
// this list from git history without re-verifying each id.
//
// 2026-08-21: added happysrv — a genuine second `sigil-node` full producer,
// confirmed dual-producing and meshed with Epsilon since 2026-08-20. THIS is
// the list that actually matters (consumed by `sigil_bootstrap_peers()` →
// `for_sigil()`, the real dial path sigil-top uses) — an earlier attempt to
// add happysrv to `sigil_net::DEFAULT_BOOTSTRAP_PEERS` (a same-named-looking
// but entirely different, effectively DEAD constant in the `sigil` repo) was
// a no-op that shipped as v7.1.44 without changing client behavior at all.
// If you're here fixing a "sigil-top only shows N-1 peers" report again,
// this is the list to edit — not the one in `sigil-net`.
pub const SIGIL_BOOTSTRAP_PEERS: &[(&str, &str)] = &[
    ("epsilon-sigil", "/ip4/89.149.241.126/tcp/9501/p2p/12D3KooWQ1E42MDH2BVcC1qp5bo6oydPptA6VBbgXcAt3gaTMSof"),
    // 2026-10-01: happysrv (159.195.108.96) REMOVED — dark for days; every client wasted two dials a cycle
    // on it (:9501 and :853) forever. Added five docker `sigil-node` followers on Epsilon (host network,
    // fixed public ports 9503 + 9521..9524, firewall opened, same-height with the producer when added)
    // so a stock client sees >1 peer out of the box. They are real full nodes (they serve backfill).
    // Re-verify each id/port before editing: `docker ps` + `journalctl`/logs `local_peer_id`.
    ("epsilon-docker4", "/ip4/89.149.241.126/tcp/9503/p2p/12D3KooWARdbyhGXQL3GQmgE7jJrDu8Gf3gUxu6oxmboUhzNfskh"),
    ("epsilon-docker5", "/ip4/89.149.241.126/tcp/9521/p2p/12D3KooWLLUue4UCrbou9ZMHVgd3Y858EVFZbKv1EAKkuHSDaF8D"),
    ("epsilon-docker6", "/ip4/89.149.241.126/tcp/9522/p2p/12D3KooWKe5KSqkSrMrGctKXGkyot84AbsPPYijo347dzVPA1FhW"),
    ("epsilon-docker7", "/ip4/89.149.241.126/tcp/9523/p2p/12D3KooWN2tkr3oKWhVzaoS2Xde3t9vvwZbe2dZTAUsFFJZUYQAy"),
    ("epsilon-docker8", "/ip4/89.149.241.126/tcp/9524/p2p/12D3KooWQutYint9GyqdZhgNEa4cQEs4urwoQGeA6xzivDyotaue"),
];

/// Firewall-friendly relay bootstrap for networks where tcp/9501 is reachable
/// from the fleet but blocked or slow from an operator desktop. This is a
/// socat-fronted path that speaks to the same SIGIL node identity, on a
/// port (853, registered for DNS-over-TLS) that reads as ordinary traffic
/// to a network filter that treats 9501 as suspicious.
///
/// 2026-08-24: added happysrv's relay. Operator-reported live: a Windows
/// client connected to Epsilon (via its own :853 relay, added earlier) but
/// never to happysrv, sitting at "mesh 1 peers" indefinitely — confirmed
/// happysrv itself was healthy and well-meshed (7 peers) via direct SSH,
/// so the gap was specifically an asymmetric block on the CLIENT's network
/// against happysrv:9501 with no fallback port to try instead. Same fix as
/// Epsilon's own :853 relay, same reasoning, mirrored onto happysrv
/// (`sigil-relay853.service`, verified externally reachable before this
/// shipped).
pub const SIGIL_RELAY853_BOOTSTRAP_PEERS: &[(&str, &str)] = &[
    ("epsilon-relay853", "/ip4/89.149.241.126/tcp/853/p2p/12D3KooWQ1E42MDH2BVcC1qp5bo6oydPptA6VBbgXcAt3gaTMSof"),
    // happysrv-relay853 removed 2026-10-01 together with happysrv (dark).
];

/// v0.57 (sync): well-known path where a sigil-node PRODUCER publishes its libp2p peer-id, so a
/// CO-LOCATED sigil-top monitor can auto-dial it over loopback. `SIGIL_PEERID_FILE` overrides;
/// the default is a FIXED path (NOT `temp_dir()`, which honors `TMPDIR` and would differ between
/// the producer's systemd env and an operator shell that sets `TMPDIR`) so both sides agree.
pub fn sigil_peerid_path() -> std::path::PathBuf {
    if let Ok(p) = std::env::var("SIGIL_PEERID_FILE") {
        if !p.trim().is_empty() {
            return std::path::PathBuf::from(p);
        }
    }
    #[cfg(windows)]
    {
        std::env::temp_dir().join("sigil-node-g0.peerid")
    }
    #[cfg(not(windows))]
    {
        std::path::PathBuf::from("/tmp/sigil-node-g0.peerid")
    }
}

/// Producer side: publish our peer-id to [`sigil_peerid_path`] so a co-located monitor can dial
/// us first. Best-effort; the caller logs any error and never treats it as fatal.
pub fn publish_sigil_peerid(peer_id: &str) -> std::io::Result<()> {
    std::fs::write(sigil_peerid_path(), peer_id.trim())
}

/// Monitor side: if a sigil-node producer is running on THIS box — it published its peer-id AND
/// `127.0.0.1:9501` is accepting — return its loopback multiaddr so [`NetworkManager::for_sigil`]
/// dials it FIRST. Loopback specifically: the public-IP bootstrap entry (`89.149.241.126:9501`)
/// is unreachable same-box on Epsilon (hairpin/firewall on `:9501`), which is WHY a monitor next
/// to a tip-complete producer still crawled the remote fleet. `None` when absent/stale (standalone
/// monitor, or Windows) → normal fleet bootstrap, costing only one short connect probe.
fn detect_local_producer() -> Option<String> {
    let pid = std::fs::read_to_string(sigil_peerid_path()).ok()?;
    let pid = pid.trim();
    if !pid.starts_with("12D3Koo") || pid.len() < 46 {
        return None; // not a plausible libp2p PeerId — ignore a garbage/partial file
    }
    let addr: std::net::SocketAddr = "127.0.0.1:9501".parse().ok()?;
    // Confirm the producer is LIVE before adding it, so a stale file never becomes a dead
    // bootstrap entry. One-time 300ms probe at monitor startup.
    std::net::TcpStream::connect_timeout(&addr, std::time::Duration::from_millis(300)).ok()?;
    Some(format!("/ip4/127.0.0.1/tcp/9501/p2p/{pid}"))
}

/// SIGIL gossipsub topics — matches sigil-net crate constants.
// 2026-09-17: g0 is dead (chain reset g1 → g2 on 2026-08-28/29; sigil-net's PROTOCOL_PREFIX
// is "/sigil/g2/"). A client that keeps this list receives NO block gossip and no error —
// measured: a fully synced producer-mode sigil-top sat 1,000 blocks behind the tip. The
// live list is the network's own (`sigil_net::ALL_TOPICS`); callers pass it through
// `with_gossipsub_topics`. This default only has to be a g2 list, not the complete one.
pub const SIGIL_TOPICS: &[&str] = &[
    "/sigil/g2/blocks",
    "/sigil/g2/peer-heights",
    "/sigil/g2/tip-proofs",
    "/sigil/g2/txs",
    "/sigil/g2/release",
    "/sigil/g2/finality-votes",
];

/// How many top-entangled peers `entangled_publish` targets when
/// `entanglement_enabled` is on. Matches gossipsub's own typical target mesh
/// degree (~6-8) — wide enough that entanglement-weighted routing doesn't
/// undershoot normal mesh propagation, narrow enough to actually express a
/// preference over plain broadcast-to-everyone.
pub const ENTANGLED_PUBLISH_TOP_N: usize = 8;

/// Extract the `/ip4/<ip>/tcp/<port>` (or ip6) endpoint prefix from a multiaddr string,
/// dropping any `/p2p/<id>` suffix. Used for ENDPOINT-based bootstrap dedup that's robust
/// to peer-id rotation: a node that doesn't persist its libp2p identity changes its id on
/// every restart, so id-based matching breaks — but the ip:port endpoint is stable.
fn ip_tcp_endpoint(ma: &str) -> Option<String> {
    let p: Vec<&str> = ma.split('/').collect();
    // ["", "ip4"|"ip6", "<ip>", "tcp", "<port>", ...]
    if p.len() >= 5 && (p[1] == "ip4" || p[1] == "ip6") && p[3] == "tcp" {
        Some(format!("/{}/{}/tcp/{}", p[1], p[2], p[4]))
    } else {
        None
    }
}

/// Host-only form of [`ip_tcp_endpoint`]: `/ip4/<ip>` with the port dropped.
/// Used to recognise that two bootstrap entries (e.g. the direct `:9501` address
/// and the firewall-friendly `:853` relay) are the SAME machine, so we never dial
/// both in parallel. Deliberately IP-based, not peer-id-based: bootstrap nodes
/// rotate their libp2p identity across restarts, which is exactly why the dial
/// loop dedupes by endpoint rather than by id.
fn ip_host(ma: &str) -> Option<String> {
    let p: Vec<&str> = ma.split("/").collect();
    if p.len() >= 3 && (p[1] == "ip4" || p[1] == "ip6") {
        Some(format!("/{}/{}", p[1], p[2]))
    } else {
        None
    }
}

/// Split comma/semicolon/whitespace-separated bootstrap multiaddrs.
fn split_bootstrap_env(value: &str) -> Vec<String> {
    value
        .split(|c: char| c == ',' || c == ';' || c.is_whitespace())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect()
}

fn bootstrap_env(name: &str) -> Option<Vec<String>> {
    let value = std::env::var(name).ok()?;
    let peers = split_bootstrap_env(&value);
    if peers.is_empty() {
        tracing::warn!(%name, "bootstrap env var was set but empty after parsing; ignoring");
        None
    } else {
        Some(peers)
    }
}

fn dedupe_bootstrap_peers(peers: Vec<String>) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for peer in peers {
        if seen.insert(peer.clone()) {
            out.push(peer);
        }
    }
    out
}

fn sigil_bootstrap_peers() -> Vec<String> {
    // Full override: when set, this is the entire bootstrap set. This is the
    // escape hatch for private fleets, Windows desktops behind restrictive
    // firewalls, or emergency peer-id rotation before a release can be cut.
    if let Some(peers) = bootstrap_env("SIGIL_BOOTSTRAP_PEERS") {
        tracing::info!(count = peers.len(), "using SIGIL_BOOTSTRAP_PEERS full override");
        return dedupe_bootstrap_peers(peers);
    }

    let mut bootstrap = Vec::new();

    // A co-located producer is the fastest and most reliable peer; only add it
    // when the full override above is absent, so SIGIL_BOOTSTRAP_PEERS remains
    // exact.
    if let Some(local) = detect_local_producer() {
        tracing::info!(target: "sigil::identity", addr = %local, "co-located producer detected — dialing it FIRST");
        bootstrap.push(local);
    }

    // Back-compat: SIGIL_BOOTSTRAP is additive. Prefer SIGIL_BOOTSTRAP_PEERS for
    // exact replacement semantics.
    if let Some(extra) = bootstrap_env("SIGIL_BOOTSTRAP") {
        tracing::info!(count = extra.len(), "using legacy SIGIL_BOOTSTRAP additive peers");
        bootstrap.extend(extra);
    }

    bootstrap.extend(SIGIL_BOOTSTRAP_PEERS.iter().map(|(_, addr)| addr.to_string()));
    bootstrap.extend(SIGIL_RELAY853_BOOTSTRAP_PEERS.iter().map(|(_, addr)| addr.to_string()));
    dedupe_bootstrap_peers(bootstrap)
}

/// Global P2P network manager — thread-safe, cloneable.
/// Wraps a tokio task running the real libp2p FluxSwarmManager.
pub struct NetworkManager {
    inner: Arc<RwLock<NetworkInner>>,
    config: NetworkConfig,
    /// Channel to send commands to the swarm event loop.
    cmd_tx: Option<mpsc::UnboundedSender<SwarmCommand>>,
    /// Application-level events surfaced by the swarm loop —
    /// gossipsub messages, peer connect/disconnect, listen-address updates.
    /// Drain via [`NetworkManager::drain_events`].
    app_events: Arc<RwLock<Vec<SwarmAppEvent>>>,
    /// Notifier signalled when new events are pushed to app_events.
    /// Subscribers use this to wake instead of polling.
    event_notify: Arc<tokio::sync::Notify>,
    /// Set of currently-connected libp2p PeerIds, shared with the swarm task.
    /// Populated on start(); empty until then. Read by `connected_peer_ids()`.
    connected: Arc<RwLock<std::collections::HashSet<libp2p::PeerId>>>,
}

/// Commands sent to the swarm event loop.
enum SwarmCommand {
    Publish { topic: String, data: Vec<u8> },
    /// Point-to-point backfill: send a request to `peer`, fulfil `resp` with the
    /// response bytes (or an error string).
    SendRequest {
        peer: libp2p::PeerId,
        payload: Vec<u8>,
        resp: tokio::sync::oneshot::Sender<Result<Vec<u8>, String>>,
    },
    /// Point-to-point backfill: answer an inbound request by its opaque u64 id.
    Respond { request_id: u64, payload: Vec<u8> },
    Shutdown,
}

struct NetworkInner {
    started: bool,
    peer_count: u32,
    dagknight_round: u64,
    sap_scores: sap::ScoreTable,
    x_algo_scores: x_algo::CrossScoreTable,
    /// Cached peer info updated by the swarm event loop.
    peers: Vec<PeerInfo>,
    /// v0.8: Mesh health metrics for SIGIL fleet dashboard
    mesh_health: MeshHealth,
    /// v0.8: Cortex-driven autonomous P2P optimizer
    #[cfg(feature = "cortex-optimizer")]
    cortex_opt: cortex_optimizer::CortexP2POptimizer,
}

/// Configuration for the Flux P2P network node.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct NetworkConfig {
    pub node_id: String,
    pub listen_addr: String,
    pub bootstrap_peers: Vec<String>,
    pub dagknight_enabled: bool,
    pub sap_enabled: bool,
    pub x_algo_enabled: bool,
    pub entanglement_enabled: bool,
    pub gossipsub_topics: Vec<String>,
}

impl Default for NetworkConfig {
    fn default() -> Self {
        NetworkConfig {
            node_id: "flux-node-0".into(),
            listen_addr: "/ip4/0.0.0.0/tcp/9003".into(),
            bootstrap_peers: DEFAULT_BOOTSTRAP_PEERS.iter()
                .map(|(_, addr)| addr.to_string())
                .collect(),
            dagknight_enabled: true,
            sap_enabled: true,
            x_algo_enabled: true,
            entanglement_enabled: true,
            gossipsub_topics: vec![
                "/qnk/mainnet-genesis/blocks".into(),
                "/flux/1/compile-request".into(),
                "/flux/1/compile-result".into(),
                "/flux/1/cache-invalidate".into(),
                "/dagknight/1/vertices".into(),
                COMBO_AFFINITY_TOPIC.into(),
            ],
        }
    }
}

impl NetworkManager {
    /// Create a new NetworkManager with the given configuration.
    pub fn new(config: NetworkConfig) -> Self {
        #[cfg(feature = "cortex-optimizer")]
        let node_id = config.node_id.clone();
        NetworkManager {
            inner: Arc::new(RwLock::new(NetworkInner {
                started: false,
                peer_count: 0,
                dagknight_round: 0,
                sap_scores: sap::ScoreTable::new(),
                x_algo_scores: x_algo::CrossScoreTable::new(),
                peers: Vec::new(),
                mesh_health: MeshHealth::new(),
                #[cfg(feature = "cortex-optimizer")]
                cortex_opt: cortex_optimizer::CortexP2POptimizer::new(&node_id),
            })),
            config,
            cmd_tx: None,
            app_events: Arc::new(RwLock::new(Vec::new())),
            event_notify: Arc::new(tokio::sync::Notify::new()),
            connected: Arc::new(RwLock::new(std::collections::HashSet::new())),
        }
    }

    /// Start the P2P network — launches the real libp2p FluxSwarmManager.
    ///
    /// Spawns a tokio task that runs the swarm event loop.
    /// The NetworkManager handle can be cloned and shared across threads.
    pub async fn start(&mut self) -> Result<(), String> {
        {
            let inner = self.inner.read();
            if inner.started {
                return Err("NetworkManager already started".into());
            }
        }

        tracing::info!(
            node_id = %self.config.node_id,
            listen = %self.config.listen_addr,
            bootstrap_count = self.config.bootstrap_peers.len(),
            "Flux P2P starting — real libp2p swarm"
        );

        // Build swarm config
        let listen_addr: libp2p::Multiaddr = self.config.listen_addr
            .parse()
            .map_err(|e| format!("Invalid listen addr '{}': {}", self.config.listen_addr, e))?;

        let bootstrap_addrs: Result<Vec<libp2p::Multiaddr>, _> = self.config.bootstrap_peers
            .iter()
            .map(|s| s.parse())
            .collect();

        let bootstrap_addrs = bootstrap_addrs
            .map_err(|e: libp2p::multiaddr::Error| format!("Invalid bootstrap addr: {}", e))?;

        let swarm_config = FluxSwarmConfig {
            node_id: self.config.node_id.clone(),
            listen_addr,
            bootstrap_peers: bootstrap_addrs,
            topics: self.config.gossipsub_topics.clone(),
            transport_mode: TransportMode::TcpOnly,
            batch_config: swarm::BatchConfig {
                max_batch_size: 64,
                flush_interval_ms: 5,
                enabled: true,
            },
            // Thread the caller-facing NetworkConfig.entanglement_enabled flag
            // into the swarm-level config that the Publish handler actually
            // reads (see `SwarmCommand::Publish` below). Before this line,
            // NetworkConfig.entanglement_enabled was set by callers (e.g.
            // sigil-node) but never consumed anywhere in this crate — the
            // swarm-level EntanglementConfig::default().enabled (always
            // `true`) was the only thing that mattered, so toggling the
            // caller-facing flag genuinely changed nothing.
            entanglement_config: entanglement::EntanglementConfig {
                prefer_knot_routing: true,
                enabled: self.config.entanglement_enabled,
                ..Default::default()
            },
        };

        // Create the real libp2p swarm and capture its app-event buffer so
        // callers of `NetworkManager::drain_events` can read messages other
        // peers publish on the gossipsub topics we subscribed to.
        let (swarm_manager, event_rx) =
            FluxSwarmManager::new(swarm_config)?;
        self.app_events = event_rx;
        // Share the swarm's connected-peer set so connected_peer_ids() can read it.
        self.connected = swarm_manager.connected.clone();

        // Channel for application commands
        let (cmd_tx, mut cmd_rx) = mpsc::unbounded_channel::<SwarmCommand>();
        self.cmd_tx = Some(cmd_tx);

        // Shared state for the event loop to update
        let inner = Arc::clone(&self.inner);
        let node_id = self.config.node_id.clone();
        let event_notify = Arc::clone(&self.event_notify);

        // Spawn the swarm event loop on tokio
        tokio::spawn(async move {
            tracing::info!(%node_id, "Flux P2P event loop started");

            // Listen + bootstrap happens inside run()
            // But run() blocks forever. We need to interleave application commands.
            // Strategy: spawn run() on a separate task, poll events + commands here.
            let mut swarm = swarm_manager;

            // Start listening
            if let Err(e) = swarm.swarm.listen_on(swarm.listen_addr.clone()) {
                tracing::error!(%e, "Failed to listen");
                return;
            }

            // Bootstrap Kademlia
            let _ = swarm.swarm.behaviour_mut().kademlia.bootstrap();

            // Mark started — BOTH the outer NetworkManager's shared `inner`
            // state AND the FluxSwarmManager's own `started` flag. The
            // latter is the gate that `swarm.publish()` checks (swarm.rs:423);
            // forgetting it makes every publish() silently return
            // "Swarm not started", which was the actual root cause of the
            // rocky-83 / P3-demo drain_events bug. The cmd_rx loop below
            // calls `swarm.publish(...)` with `let _ = ...` (line 267
            // before this fix), so the error was getting swallowed.
            // tests/two_node_gossipsub.rs verifies the fix.
            {
                let mut inner = inner.write();
                inner.started = true;
            }
            swarm.started = true;

            // v0.35 (sync-earlier #2): EAGER one-shot dial of every bootstrap
            // endpoint at startup. kademlia.bootstrap() above only schedules a
            // DHT lookup; without this, the first PeerConnected waits either on
            // that lookup OR on the 5s mesh-maintenance timer's first tick — so
            // time-to-first-peer carried an avoidable 1-5s gap even when the
            // bootstrap ip:ports are up and reachable right now. Dial them
            // immediately using the SAME bare-endpoint path the retry arm uses
            // (strip /p2p/ → id-rotation-immune; Identify learns the real id
            // post-handshake). No-op once connected; the retry timer still
            // self-heals drops. This is the single cheapest first-peer win.
            for addr in &swarm.bootstrap_peers_cache.clone() {
                let target = ip_tcp_endpoint(&addr.to_string())
                    .unwrap_or_else(|| addr.to_string());
                match target.parse::<libp2p::Multiaddr>() {
                    Ok(ma) => if let Err(e) = swarm.swarm.dial(ma) {
                        tracing::debug!(%target, %e, "eager bootstrap dial failed (retry timer will catch it)");
                    },
                    Err(e) => tracing::debug!(%target, %e, "bad bootstrap endpoint (eager dial)"),
                }
            }

            // Batch flush timer
            let mut flush_interval = tokio::time::interval(
                std::time::Duration::from_millis(swarm.batch_config.flush_interval_ms)
            );

            // v0.28: bootstrap MESH-MAINTENANCE timer — steady 5s; re-dials MISSING peers
            // (not only when the pool is empty). See the retry arm below.
            let mut retry_interval = tokio::time::interval(
                std::time::Duration::from_secs(1)
            );
            let mut bootstrap_retry: std::collections::HashMap<String, (u8, std::time::Instant)> =
                std::collections::HashMap::new();

            loop {
                tokio::select! {
                    // Batch flush tick
                    _ = flush_interval.tick() => {
                        swarm.flush_all();
                    }

                    // Connection retry — per-endpoint backoff.
                    _ = retry_interval.tick() => {
                        // v0.28 MESH-MAINTENANCE FIX (connections issue): re-dial any bootstrap
                        // peer that ISN'T currently connected — every tick, not only when
                        // peer_count==0. Before this, a dropped bootstrap peer (e.g. 4→3) was
                        // never re-connected while others remained, so the pool silently thinned
                        // toward a single point of failure (the "connections issue"). Connected
                        // peers are skipped via their /p2p/<id>, so it's a no-op at full mesh and
                        // a steady self-heal otherwise. (No backoff: 4 cheap dials/5s is fine, and
                        // a thin pool must recover promptly, not exponentially slowly.)
                        if !swarm.bootstrap_peers_cache.is_empty() {
                            // v0.30 (connections fixed for good): dedup by ENDPOINT (ip4+tcp), NOT
                            // peer-id — bootstrap sigil-nodes that don't persist their libp2p identity
                            // ROTATE their id every restart, so a hardcoded /p2p/<id> goes stale and
                            // the dial is rejected on mismatch (the node capped at 3/4 despite all
                            // bootstraps being up). Build the set of connected /ip4/_/tcp/_ endpoints;
                            // for any bootstrap endpoint NOT connected, dial the BARE address (strip
                            // /p2p/) — we reach WHOEVER is listening there regardless of their current
                            // id, and Identify learns the real id post-handshake (Kademlia adopts it).
                            // Immune to id rotation; a no-op at full mesh.
                            let connected_eps: std::collections::HashSet<String> =
                                swarm.connected_peers().into_iter()
                                    .filter_map(|pi| ip_tcp_endpoint(&pi.multiaddr)).collect();
                            // 2026-08-26 (rocky-win): also track which HOSTS we already reach.
                            // The bootstrap list carries two addresses per machine - the direct
                            // :9501 and the :853 relay - and endpoint-dedup treats them as two
                            // different peers, so both got dialled every cycle. That is two
                            // connections to ONE peer id; libp2p prunes the duplicate, and the
                            // response in flight on the pruned connection dies with it. Measured
                            // live: 4 connections to 2 peers, 12 disconnects per 4 min; blocking
                            // :853 at the firewall cut that to 2 connections and 3 disconnects.
                            // Skipping a host we already reach makes the relay a true FALLBACK:
                            // a node that genuinely cannot reach :9501 has no connection to that
                            // host, so it still dials :853 exactly as before.
                            let connected_hosts: std::collections::HashSet<String> =
                                connected_eps.iter().filter_map(|e| ip_host(e)).collect();
                            let pool_empty = connected_eps.is_empty();
                            let now = std::time::Instant::now();
                            for addr in &swarm.bootstrap_peers_cache.clone() {
                                let ep = ip_tcp_endpoint(&addr.to_string());
                                if let Some(ref e) = ep {
                                    if connected_eps.contains(e) {
                                        bootstrap_retry.remove(e);
                                        continue; // already connected here
                                    }
                                    // Same machine already reached on another port (direct vs
                                    // :853 relay) - do not open a second, duplicate connection.
                                    if ip_host(e).is_some_and(|h| connected_hosts.contains(&h)) {
                                        bootstrap_retry.remove(e);
                                        continue;
                                    }
                                }
                                let target = ep.clone().unwrap_or_else(|| addr.to_string());
                                let retry = bootstrap_retry.entry(target.clone()).or_insert((0, now));
                                if now < retry.1 {
                                    continue;
                                }
                                // v0.31 FAST FIRST PEER: with ZERO connected peers the node is
                                // useless — sync gated, mining blind — so recover at 1/2/4s
                                // instead of 3/6/12s (measured: eager dial + mesh registration
                                // lands a reachable peer in 1-4s; a missed eager dial shouldn't
                                // triple that). With a non-empty pool the gentler 3/6/12s holds
                                // (a missing 4th peer is not urgent; don't hammer dead hosts).
                                let delay_secs = match (pool_empty, retry.0) {
                                    (true, 0) => 1,
                                    (true, 1) => 2,
                                    (true, _) => 4,
                                    (false, 0) => 3,
                                    (false, 1) => 6,
                                    (false, _) => 12,
                                };
                                retry.0 = retry.0.saturating_add(1);
                                retry.1 = now + std::time::Duration::from_secs(delay_secs);
                                match target.parse::<libp2p::Multiaddr>() {
                                    Ok(ma) => if let Err(e) = swarm.swarm.dial(ma) {
                                        if pool_empty {
                                            tracing::warn!(%target, %e, next_retry_secs = delay_secs, "bootstrap dial failed while peer pool is empty");
                                        } else {
                                            tracing::debug!(%target, %e, next_retry_secs = delay_secs, "bootstrap bare re-dial failed");
                                        }
                                    },
                                    Err(e) => tracing::debug!(%target, %e, "bad bootstrap endpoint"),
                                }
                            }
                            if pool_empty {
                                tracing::warn!(bootstrap_count = swarm.bootstrap_peers_cache.len(), "no connected peers — retrying bootstrap set with 3/6/12s backoff");
                            }
                        }
                    }

                    // Swarm event
                    event = swarm.swarm.select_next_some() => {
                        swarm.handle_swarm_event(event);

                        // Wake subscribers — new events may have been pushed
                        event_notify.notify_one();

                        // Update shared peer state
                        let peers: Vec<PeerInfo> = swarm.connected_peers()
                            .into_iter().cloned().collect();
                        let count = peers.len() as u32;
                        {
                            let mut inner = inner.write();
                            inner.peer_count = count;
                            inner.peers = peers;
                        }
                    }

                    // Application command
                    cmd = cmd_rx.recv() => {
                        match cmd {
                            Some(SwarmCommand::Publish { topic, data }) => {
                                // Make entanglement_enabled actually mean something: when on,
                                // route through the QtFT-inspired entanglement-weighted mesh
                                // (`entangled_publish`) instead of always broadcasting. Before
                                // this branch, EVERY publish — regardless of the flag — went
                                // straight to `swarm.publish()`; the flag was read (see the
                                // NetworkConfig -> FluxSwarmConfig threading above) but nothing
                                // acted on it. `entangled_publish` already falls back to a full
                                // broadcast when no entangled peers are known yet (e.g. right
                                // after startup, before any inbound gossip has fed the router),
                                // so this is safe from the very first publish call, not just
                                // once scores have warmed up.
                                //
                                // 2026-09-12 (rocky-bps100-0912): `entangled_publish` is a heuristic that
                                // SKIPS the publish outright when no known peer clears its min score
                                // (`swarm.rs` says so itself: "NOT a substitute for reliable full-mesh
                                // delivery on consensus-critical topics (blocks, tip-proofs) — callers on
                                // those topics should keep using plain `publish()`"). Yet EVERY publish,
                                // blocks and finality votes included, was routed through it whenever the
                                // flag was on — and sigil-node sets it on. MEASURED on the live g2 pair:
                                // the follower's gossip receive rate ran 27–40% below the producer's mint
                                // rate, and after a reconnect (scores reset) collapsed to ~8 blk/s while
                                // bytes still flowed and backfill carried the rest — exactly the shape of
                                // a publish that fires only when a score happens to clear. Only the flux
                                // combo-affinity topic (informational) keeps the entangled path; everything
                                // else is a plain, unconditional gossipsub publish.
                                let entangled = swarm.entanglement.config.enabled && topic == COMBO_AFFINITY_TOPIC;
                                let res = if entangled {
                                    swarm.entangled_publish(&topic, data, ENTANGLED_PUBLISH_TOP_N).map(|_| ())
                                } else {
                                    swarm.publish(&topic, data)
                                };
                                if let Err(e) = res {
                                    // Once a second at most: a dropped consensus publish must be visible.
                                    static LAST: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
                                    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
                                    if LAST.swap(now, std::sync::atomic::Ordering::Relaxed) != now {
                                        tracing::warn!(topic = %topic, error = %e, "gossipsub publish failed (rate-limited log)");
                                    }
                                }
                            }
                            Some(SwarmCommand::SendRequest { peer, payload, resp }) => {
                                swarm.send_request(peer, payload, resp);
                            }
                            Some(SwarmCommand::Respond { request_id, payload }) => {
                                swarm.respond(request_id, payload);
                            }
                            Some(SwarmCommand::Shutdown) => {
                                tracing::info!("Flux P2P event loop shutting down");
                                break;
                            }
                            None => break,
                        }
                    }
                }
            }
        });

        tracing::info!(
            node_id = %self.config.node_id,
            "Flux P2P launched — real libp2p swarm with Noise/Yamux/gossipsub/Kademlia"
        );

        Ok(())
    }

    /// Stop the P2P network.
    pub async fn stop(&self) -> Result<(), String> {
        if let Some(ref tx) = self.cmd_tx {
            let _ = tx.send(SwarmCommand::Shutdown);
        }
        let mut inner = self.inner.write();
        inner.started = false;
        tracing::info!("Flux P2P stopped");
        Ok(())
    }

    /// Publish a message to a gossipsub topic.
    /// Drain pending application events accumulated by the swarm loop since
    /// the last call. Returns an empty Vec if nothing arrived.
    ///
    /// The shared buffer is cleared after this call — events are never
    /// surfaced twice. Call this from a periodic tick in your application
    /// loop (sigil-node calls it once per heartbeat in `run_start`).
    pub fn drain_events(&self) -> Vec<SwarmAppEvent> {
        let mut guard = self.app_events.write();
        std::mem::take(&mut *guard)
    }

    /// Subscribe to a specific gossipsub topic. Returns a non-blocking receiver
    /// that yields `(topic, Vec<u8>)` tuples for each message on that topic.
    /// Event-driven — no polling delay. Call `try_recv()` in your event loop.
    ///
    /// Uses a broadcast fan-out: the swarm's event buffer is shared, and the
    /// subscription task wakes on a notifier instead of sleeping. Multiple
    /// subscribers can coexist; each gets its own copy of matching messages.
    pub fn subscribe(&self, topic_filter: &str) -> tokio::sync::mpsc::UnboundedReceiver<(String, Vec<u8>)> {
        let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
        let filter = topic_filter.to_string();
        let events = self.app_events.clone();
        let notify = self.event_notify.clone();
        tokio::spawn(async move {
            loop {
                notify.notified().await;
                let mut guard = events.write();
                let matching: Vec<(String, Vec<u8>)> = guard.iter().filter_map(|ev| {
                    match ev {
                        SwarmAppEvent::GossipsubMessage { topic, data, .. } if *topic == filter => {
                            Some((topic.clone(), data.clone()))
                        }
                        _ => None,
                    }
                }).collect();
                guard.retain(|ev| {
                    !matches!(ev, SwarmAppEvent::GossipsubMessage { topic, .. } if *topic == filter)
                });
                drop(guard);
                for msg in matching {
                    if tx.send(msg).is_err() {
                        return;
                    }
                }
            }
        });
        rx
    }

    /// Synchronous wrapper: block the calling thread until a message arrives
    /// on the given topic. For use in non-async contexts (e.g. sigil-top's
    /// TUI event loop). Returns `None` if the subscription was dropped.
    pub fn subscribe_blocking(&self, topic_filter: &str) -> std::sync::mpsc::Receiver<(String, Vec<u8>)> {
        let (tx, rx) = std::sync::mpsc::channel();
        let filter = topic_filter.to_string();
        let events = self.app_events.clone();
        let notify = self.event_notify.clone();
        std::thread::spawn(move || {
            let rt = tokio::runtime::Builder::new_current_thread()
                .enable_time().build().unwrap();
            rt.block_on(async move {
                loop {
                    notify.notified().await;
                    let mut guard = events.write();
                    let matching: Vec<(String, Vec<u8>)> = guard.iter().filter_map(|ev| {
                        match ev {
                            SwarmAppEvent::GossipsubMessage { topic, data, .. } if *topic == filter => {
                                Some((topic.clone(), data.clone()))
                            }
                            _ => None,
                        }
                    }).collect();
                    guard.retain(|ev| {
                        !matches!(ev, SwarmAppEvent::GossipsubMessage { topic, .. } if *topic == filter)
                    });
                    drop(guard);
                    for msg in matching {
                        if tx.send(msg).is_err() {
                            return;
                        }
                    }
                }
            });
        });
        rx
    }

    pub fn publish(&self, topic: &str, data: Vec<u8>) -> Result<(), String> {
        match &self.cmd_tx {
            Some(tx) => {
                tx.send(SwarmCommand::Publish {
                    topic: topic.to_string(),
                    data,
                }).map_err(|e| format!("Publish channel closed: {}", e))
            }
            None => Err("NetworkManager not started".into()),
        }
    }

    /// Publish combo profile (from a recent supersonic combo run) for affinity.
    /// Nodes call this after `flux_combo_supersonic` to let the mesh know their speed.
    pub fn publish_combo_profile(&self, crate_name: &str, predicted_ms: f64, confidence: f64) -> Result<(), String> {
        self.publish(COMBO_AFFINITY_TOPIC, format!(r#"{{"crate":"{}","predicted_ms":{},"confidence":{}}}"#, crate_name, predicted_ms, confidence).into_bytes())
    }

    /// v0.7.0: Publish a compile request to the fleet. Build nodes subscribed
    /// to /flux/1/compile-request pick it up, compile the package, and publish
    /// results to /flux/1/compile-result with the same request_id.
    /// Returns the request_id so the caller can correlate results.
    pub fn request_compile(&self, package: &str, workspace: &str, release: bool) -> Result<String, String> {
        let request_id = format!("compile-{}-{}",
            package,
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_millis()
        );
        let payload = serde_json::json!({
            "request_id": request_id,
            "package": package,
            "workspace": workspace,
            "release": release,
            "requester": self.config.node_id,
            "ts_unix": std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_secs()
        });
        let data = serde_json::to_vec(&payload)
            .map_err(|e| format!("json encode: {e}"))?;
        self.publish("/flux/1/compile-request", data)?;
        Ok(request_id)
    }

    /// v0.7.0: Publish a compile result back to the fleet. Build nodes call
    /// this after completing a compile requested via /flux/1/compile-request.
    pub fn publish_compile_result(
        &self,
        request_id: &str,
        package: &str,
        success: bool,
        elapsed_ms: u64,
        binary_path: Option<&str>,
        blake3_hex: Option<&str>,
    ) -> Result<(), String> {
        let payload = serde_json::json!({
            "request_id": request_id,
            "package": package,
            "success": success,
            "elapsed_ms": elapsed_ms,
            "binary_path": binary_path,
            "blake3_hex": blake3_hex,
            "builder": self.config.node_id,
            "ts_unix": std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_secs()
        });
        let data = serde_json::to_vec(&payload)
            .map_err(|e| format!("json encode: {e}"))?;
        self.publish("/flux/1/compile-result", data)
    }

    /// v0.7.0: Subscribe to compile results matching a specific request_id.
    /// Returns a receiver that yields (request_id, package, success, elapsed_ms).
    pub fn subscribe_compile_results(
        &self,
        request_id_filter: &str,
    ) -> std::sync::mpsc::Receiver<(String, String, bool, u64)> {
        let (tx, rx) = std::sync::mpsc::channel();
        let filter = request_id_filter.to_string();
        let events = self.app_events.clone();
        let notify = self.event_notify.clone();
        std::thread::spawn(move || {
            let rt = tokio::runtime::Builder::new_current_thread()
                .enable_time().build().unwrap();
            rt.block_on(async move {
                loop {
                    notify.notified().await;
                    let mut guard = events.write();
                    let matching: Vec<(String, String, bool, u64)> = guard.iter().filter_map(|ev| {
                        match ev {
                            SwarmAppEvent::GossipsubMessage { topic, data, .. }
                                if topic == "/flux/1/compile-result" =>
                            {
                                if let Ok(payload) = serde_json::from_slice::<serde_json::Value>(data) {
                                    let rid = payload.get("request_id")
                                        .and_then(|v| v.as_str())
                                        .unwrap_or("");
                                    if rid == filter {
                                        let pkg = payload.get("package")
                                            .and_then(|v| v.as_str())
                                            .unwrap_or("unknown");
                                        let ok = payload.get("success")
                                            .and_then(|v| v.as_bool())
                                            .unwrap_or(false);
                                        let ms = payload.get("elapsed_ms")
                                            .and_then(|v| v.as_u64())
                                            .unwrap_or(0);
                                        return Some((rid.to_string(), pkg.to_string(), ok, ms));
                                    }
                                }
                                None
                            }
                            _ => None,
                        }
                    }).collect();
                    guard.retain(|ev| {
                        !matches!(ev, SwarmAppEvent::GossipsubMessage { topic, .. } if topic == "/flux/1/compile-result")
                    });
                    drop(guard);
                    for msg in matching {
                        if tx.send(msg).is_err() {
                            return;
                        }
                    }
                }
            });
        });
        rx
    }

    /// v0.7.0: Push a block sync progress update to the application event
    /// channel. Sigil-top calls this from its block sync loop so the TUI
    /// can render a live sync gauge without polling.
    pub fn push_sync_progress(&self, height: u64, hash_hex: &str, peer_best_height: u64, total_synced: u64) {
        let peer_count = self.inner.read().peers.len();
        self.app_events.write().push(SwarmAppEvent::SyncProgress {
            height,
            hash_hex: hash_hex.to_string(),
            peer_best_height,
            total_synced,
            peer_count,
        });
    }

    /// Check if the network is running.
    pub fn is_running(&self) -> bool {
        self.inner.read().started
    }

    /// Get current peer count.
    pub fn peer_count(&self) -> u32 {
        self.inner.read().peer_count
    }

    /// Get the current DAGKnight round.
    pub fn dagknight_round(&self) -> u64 {
        self.inner.read().dagknight_round
    }

    /// Get the libp2p PeerIds we're currently connected to. The application
    /// picks one of these to send a backfill request to via `send_request`.
    pub fn connected_peers(&self) -> Vec<libp2p::PeerId> {
        self.connected.read().iter().copied().collect()
    }

    /// Get full connected-peer info (multiaddr, protocols, agent version).
    /// Updated by the swarm event loop from Identify + ConnectionEstablished.
    pub fn connected_peer_infos(&self) -> Vec<PeerInfo> {
        self.inner.read().peers.clone()
    }

    // ── Point-to-point backfill (request-response over /sigil/backfill/1) ──

    /// Send a backfill request to `peer` and await the response bytes.
    /// Returns Err on timeout, dial failure, disconnect, or if the network
    /// is not started. Payload is opaque (the application encodes block types).
    pub async fn send_request(&self, peer: libp2p::PeerId, payload: Vec<u8>) -> Result<Vec<u8>, String> {
        let tx = match &self.cmd_tx {
            Some(tx) => tx.clone(),
            None => return Err("NetworkManager not started".into()),
        };
        let (resp_tx, resp_rx) = tokio::sync::oneshot::channel();
        tx.send(SwarmCommand::SendRequest { peer, payload, resp: resp_tx })
            .map_err(|e| format!("Request channel closed: {}", e))?;
        match resp_rx.await {
            Ok(result) => result,
            Err(_) => Err("Request dropped before a response arrived".into()),
        }
    }

    /// Answer an inbound backfill request surfaced via
    /// `SwarmAppEvent::InboundRequest`. Pass the same opaque `request_id`.
    /// Fire-and-forget; if the network is not started or the id is unknown,
    /// the request simply goes unanswered (the peer sees a timeout).
    pub fn respond(&self, request_id: u64, payload: Vec<u8>) {
        if let Some(ref tx) = self.cmd_tx {
            let _ = tx.send(SwarmCommand::Respond { request_id, payload });
        }
    }

    /// Get SAP peer score for a given peer ID.
    /// Record the outcome of ONE range/backfill request against a peer.
    ///
    /// Until 2026-08-27 the SAP table was declared, weighted, tuned by `flux_tune`, and
    /// reported by `flux_sap_status` — while nothing outside `flux-webcam` ever wrote a
    /// score into it. Every peer therefore sat at its default, `correlate_with_sap` had no
    /// callers, and X-Algo's "Peer Consensus" component had no consensus to measure. The
    /// numbers moved when you tuned the weights and meant nothing, which is worse than
    /// having no score at all: a dial that looks like a measurement.
    ///
    /// The sync layer already knows all of this per peer and was throwing it away:
    ///
    /// * `blocks` — what the peer actually DELIVERED, which is contribution. An empty
    ///   reply (`blocks == 0`) is a peer that answered without helping; on this network
    ///   that was 28 of 38 requests while the frontier sat frozen, and no score noticed.
    /// * `latency_ms` — how long it took, which is the only component meaningful with a
    ///   single peer.
    /// * `accepted` — whether OUR store took the blocks. A peer serving well-formed but
    ///   unlinkable data is not an honest fast peer, and only this distinguishes them.
    ///
    /// EMA-smoothed inside `ScoreTable::update`, so one bad response does not condemn a
    /// peer and one good one does not redeem it.
    pub fn observe_peer_response(
        &self,
        peer_id: &str,
        blocks: u64,
        latency_ms: f64,
        accepted: bool,
    ) {
        if !self.config.sap_enabled {
            return;
        }
        let peer = sap::PeerId::from(peer_id);
        let mut inner = self.inner.write();
        // Contribution saturates at a full chunk: a peer that serves 10k blocks is not
        // "ten times better" than one serving 1k, it is simply doing the job.
        let contribution = (blocks as f64 / 10_000.0).clamp(0.0, 1.0);
        // 1.0 under 100 ms, decaying to 0 at 1 s — the same shape `update_latency`
        // documents, kept here so a caller sees one consistent scale.
        let latency = (1.0 - ((latency_ms - 100.0) / 900.0)).clamp(0.0, 1.0);
        // Accuracy is about HONESTY, not speed: did what arrived actually splice?
        let accuracy = if accepted { 1.0 } else { 0.0 };
        let prev = inner.sap_scores.get_full(&peer).map(|s| s.components.clone());
        let uptime = prev.as_ref().map(|c| (c.uptime + 0.05).min(1.0)).unwrap_or(0.1);
        let stake = prev.as_ref().map(|c| c.stake).unwrap_or(0.0);
        inner.sap_scores.update(
            peer,
            sap::SAPComponents { contribution, latency, stake, accuracy, uptime },
        );
    }

    /// Every peer's current SAP score, highest first — the real table, for a status
    /// surface that until now had nothing genuine to show.
    pub fn sap_top_peers(&self, n: usize) -> Vec<(String, f64, sap::SAPComponents)> {
        let inner = self.inner.read();
        inner
            .sap_scores
            .top_peers(n)
            .into_iter()
            .map(|s| (s.peer.0.clone(), s.total, s.components.clone()))
            .collect()
    }

    pub fn sap_score(&self, peer_id: &str) -> Option<f64> {
        let inner = self.inner.read();
        inner.sap_scores.get(&sap::PeerId::from(peer_id))
    }

    /// Get X-Algo composite score for a given peer ID.
    pub fn x_algo_score(&self, peer_id: &str) -> Option<x_algo::CrossScore> {
        let inner = self.inner.read();
        inner.x_algo_scores.get(&x_algo::PeerId::from(peer_id))
    }

    /// Update DAGKnight round (called when new blocks are committed).
    pub fn advance_round(&self, round: u64) {
        self.inner.write().dagknight_round = round;
    }

    /// Create a NetworkManager pre-configured for the Flux compile mesh.
    /// Uses port 9003, compile-request/compile-result topics, and the
    /// Delta+Epsilon bootstrap. For distributed compilation across the fleet.
    pub fn for_fleet_compile(node_name: &str) -> Self {
        let mut config = NetworkConfig::default();
        config.node_id = format!("flux-compile-{node_name}-{}", std::process::id());
        config.listen_addr = "/ip4/0.0.0.0/tcp/0".into(); // ephemeral
        config.gossipsub_topics = vec![
            "/flux/1/compile-request".into(),
            "/flux/1/compile-result".into(),
            "/flux/1/cache-invalidate".into(),
            "/flux/1/rev-snapshot".into(),
        ];
        config.bootstrap_peers = DEFAULT_BOOTSTRAP_PEERS.iter()
            .map(|(_, addr)| addr.to_string())
            .collect();
        config.dagknight_enabled = false;
        config.sap_enabled = false;
        config.x_algo_enabled = false;
        config.entanglement_enabled = false;
        Self::new(config)
    }

    /// Create a NetworkManager pre-configured for the SIGIL block mesh.
    /// Uses port 9501, SIGIL topics, and the 4-node testnet bootstrap.
    /// Replace the gossipsub topic list before `start()`. The swarm subscribes to exactly
    /// these when it is built, and gossipsub only delivers a topic's messages to peers
    /// that subscribed to it — so a client on the wrong list receives NOTHING and sees no
    /// error. `for_sigil` seeds the legacy `/sigil/g0/*` list; the live SIGIL network is
    /// `sigil-g2` (`sigil_net::ALL_TOPICS`), and 2026-09-17 a fully synced producer-mode
    /// sigil-top sat 1,000 blocks behind the tip for exactly this reason.
    pub fn with_gossipsub_topics(mut self, topics: impl IntoIterator<Item = impl Into<String>>) -> Self {
        self.config.gossipsub_topics = topics.into_iter().map(Into::into).collect();
        self
    }

    pub fn for_sigil(node_name: &str) -> Self {
        let mut config = NetworkConfig::default();
        // v0.31: STABLE per-install identity. node_id used to embed `{pid}`, and the libp2p
        // keypair is derived from node_id (`keypair_from_seed`) — so the peer-id CHANGED on
        // EVERY restart. Peers cache the dead id, the fresh id looks like a brand-new node each
        // launch, and the mesh kept capping at 3/4 peers (rotation never lets the pool fill).
        // Persist a random per-install token once and reuse it → peer-id stable across restarts
        // AND unique per install. (`SIGIL_TOP_IDENTITY` env pins it explicitly.)
        let (id_token, minted, id_path) = sigil_install_id();
        config.node_id = format!("sigil-top-{node_name}-{id_token}");
        let peer_id = crate::swarm::peer_id_string(&config.node_id);
        // ── DETAILED IDENTITY DEBUG (v0.31) ──────────────────────────────────────────────────
        tracing::info!(target: "sigil::identity", node_id = %config.node_id, peer_id = %peer_id,
            source = if minted { "minted-first-launch" } else { "persisted" },
            path = %id_path.display(), "SIGIL identity resolved (stable across restarts)");
        // v0.32.5: NO eprintln here — the sigil-top TUI owns the terminal, so raw stderr writes
        // corrupt the ratatui display ("ui sucks in terminal linux"). The identity is logged via
        // `tracing` above — RUST_LOG=sigil::identity=info to see it headless — never the raw screen.
        config.listen_addr = "/ip4/0.0.0.0/tcp/0".into(); // ephemeral
        config.gossipsub_topics = SIGIL_TOPICS.iter().map(|s| s.to_string()).collect();
        // SIGIL_BOOTSTRAP_PEERS is a FULL env override; legacy SIGIL_BOOTSTRAP
        // is additive. Built-ins include the 4 fleet nodes plus the Epsilon
        // relay853 fallback for restrictive networks.
        config.bootstrap_peers = sigil_bootstrap_peers();
        // ── DETAILED BOOTSTRAP DEBUG (v0.31): every bootstrap addr + whether Kademlia can seed ──
        // from it. A bare /ip4/IP/tcp/PORT (no /p2p/<PeerId>) registers under OUR id → DHT never
        // seeds → "0 peers". v0.32.5: logged via `tracing` ONLY (no eprintln — it corrupts the TUI).
        for (i, b) in config.bootstrap_peers.iter().enumerate() {
            let has_pid = b.contains("/p2p/");
            tracing::debug!(target: "sigil::identity", idx = i, addr = %b, has_peer_id = has_pid, "bootstrap peer");
        }
        // Disable DAGKnight/SAP/X-Algo for light clients — only need gossipsub
        config.dagknight_enabled = false;
        config.sap_enabled = false;
        config.x_algo_enabled = false;
        config.entanglement_enabled = false;
        Self::new(config)
    }

    /// Get a summary of the network state (for MCP tools / stats).
    pub fn summary(&self) -> NetworkSummary {
        let inner = self.inner.read();
        let mut health = inner.mesh_health.clone();
        health.connected_peers = inner.peer_count;
        health.update_quality();
        NetworkSummary {
            node_id: self.config.node_id.clone(),
            started: inner.started,
            peer_count: inner.peer_count,
            dagknight_round: inner.dagknight_round,
            sap_entries: inner.sap_scores.len(),
            x_algo_entries: inner.x_algo_scores.len(),
            listen_addr: self.config.listen_addr.clone(),
            topics: self.config.gossipsub_topics.clone(),
            bootstrap_peers: self.config.bootstrap_peers.clone(),
            mesh_health: Some(health),
        }
    }

    /// v0.8: Get live mesh health metrics for SIGIL fleet dashboard.
    pub fn mesh_health(&self) -> MeshHealth {
        let inner = self.inner.read();
        let mut h = inner.mesh_health.clone();
        h.connected_peers = inner.peer_count;
        h.update_quality();
        h
    }

    /// v0.8: Record a block propagation latency sample.
    pub fn record_block_latency(&self, latency_ms: f64, peer_height: Option<u64>) {
        let mut inner = self.inner.write();
        inner.mesh_health.record_latency(latency_ms);
        inner.mesh_health.messages_processed += 1;
        if let Some(h) = peer_height {
            inner.mesh_health.peer_heights.insert("last".into(), h);
        }
    }

    /// 2026-09-07 (K-gauge v2): record what a peer said about its chain on the
    /// peer-heights topic, keyed by its peer_id. See [`PeerChainView`].
    pub fn record_peer_view(&self, peer_id: &str, view: PeerChainView) {
        self.inner.write().mesh_health.record_peer_view(peer_id, view);
    }

    /// 2026-09-07 (K-gauge v2): refresh this node's own chain view (what it publishes).
    pub fn set_local_view(&self, view: PeerChainView) {
        self.inner.write().mesh_health.local_view = Some(view);
    }

    // ── v0.8: Cortex-driven autonomous P2P optimization ──

    /// Feed observed P2P metrics into the Cortex optimizer.
    /// Call periodically (every few seconds) with current SAP scores and mesh state.
    #[cfg(feature = "cortex-optimizer")]
    pub fn observe_cortex(&self, metrics: &cortex_optimizer::P2PMetrics) {
        self.inner.write().cortex_opt.observe(metrics);
    }

    /// Run the Cortex optimization loop against current P2P state.
    /// Returns recommended SAP/X-Algo weight adjustments, batch config,
    /// predicted mesh health, and preferred compile nodes.
    ///
    /// The caller should apply the returned weights to SAP/X-Algo scorers
    /// and update the batch configuration for optimal throughput.
    #[cfg(feature = "cortex-optimizer")]
    pub fn optimize_cortex(
        &self,
        preset: flux_optimize::OptimizationPreset,
    ) -> cortex_optimizer::CortexP2PResult {
        // Collect current metrics
        let inner = self.inner.read();
        let peer_count = inner.peer_count;
        let mesh = inner.mesh_health.clone();
        drop(inner);

        // Build current metrics snapshot
        let mut sap_map: std::collections::HashMap<String, f64> = std::collections::HashMap::new();
        sap_map.insert("self".to_string(), 0.8);

        let metrics = cortex_optimizer::collect_metrics(
            peer_count,
            &sap_map,
            &mesh,
            &swarm::BatchConfig::default(),
            100.0,
            std::collections::HashMap::new(),  // combo_profiles fed from live combos
        );

        // Run the optimizer
        let mut inner = self.inner.write();
        inner.cortex_opt.observe(&metrics);
        inner.cortex_opt.optimize(&metrics, preset)
    }

    /// Get a summary of Cortex optimization activity for this node.
    #[cfg(feature = "cortex-optimizer")]
    pub fn cortex_summary(&self) -> cortex_optimizer::CortexP2PSummary {
        self.inner.read().cortex_opt.summary()
    }

    /// Apply optimized weights from a CortexP2PResult to the live SAP scorer.
    /// Call this after optimize_cortex() to enact the recommendations.
    #[cfg(feature = "cortex-optimizer")]
    pub fn apply_cortex_weights(&self, result: &cortex_optimizer::CortexP2PResult) {
        let mut inner = self.inner.write();
        // Apply SAP weights by rebuilding the score table with new weights
        let w = &result.sap_weights;
        inner.sap_scores = sap::ScoreTable::with_weights(sap::SAPWeights {
            contribution_weight: w.contribution,
            latency_weight: w.latency,
            stake_weight: w.stake,
            accuracy_weight: w.accuracy,
            uptime_weight: w.uptime,
        });
        // Update mesh health predictions
        inner.mesh_health.quality = if result.predicted_peer_count >= 8 {
            "healthy".into()
        } else if result.predicted_peer_count >= 2 {
            "warming".into()
        } else {
            "empty".into()
        };
    }
}

/// Lightweight summary for MCP responses.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct NetworkSummary {
    pub node_id: String,
    pub started: bool,
    pub peer_count: u32,
    pub dagknight_round: u64,
    pub sap_entries: usize,
    pub x_algo_entries: usize,
    pub listen_addr: String,
    pub topics: Vec<String>,
    pub bootstrap_peers: Vec<String>,
    /// v0.8: Mesh health metrics for SIGIL fleet dashboard
    pub mesh_health: Option<MeshHealth>,
}

/// A view of a peer's chain view is dropped when it has not been refreshed within this
/// many milliseconds (heartbeats are published every 5 s; a departed peer must not keep
/// reporting agreement or disagreement it can no longer vouch for).
pub const PEER_VIEW_TTL_MS: u64 = 300_000;

/// 2026-09-07 (SIGIL K-gauge v2): what one node says about ITS OWN chain on the
/// `peer-heights` topic — and, when recorded by a receiver, whether that agrees with the
/// receiver's block at the same height. `tip_matches_local` / `state_root_matches_local`
/// are `None` when the comparison was not possible (peer ahead of us, height pruned from
/// the in-RAM window, or an older node that does not publish the fields yet), never a
/// guessed `false`. Before this existed the consensus gauge had no cross-node channel at
/// all: `peer_heights` was only ever written under the single key `"last"`.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct PeerChainView {
    /// The publisher's node id (its own name for itself, e.g. `sigil-g0-epsilon`).
    pub node: String,
    /// `chain.height()` on the publisher — the COUNT of applied blocks (tip index + 1).
    pub height: u64,
    /// Hex hash of the publisher's tip block (block at index `height − 1`).
    #[serde(default)]
    pub tip_hash: Option<String>,
    /// Hex `wallet_state_root` committed in that tip header — the balances root.
    #[serde(default)]
    pub state_root: Option<String>,
    /// The publisher's finalized height (braid `finalized_height()`), if it runs the braid.
    #[serde(default)]
    pub finalized: Option<u64>,
    /// Publisher's clock at publish time, ms since the epoch.
    pub ts_ms: u64,
    /// Receiver's clock when it recorded the view, ms since the epoch.
    pub seen_ms: u64,
    /// Receiver's verdict: its own block at `height − 1` has the same hash.
    #[serde(default)]
    pub tip_matches_local: Option<bool>,
    /// Receiver's verdict: its own block at `height − 1` committed the same wallet root.
    #[serde(default)]
    pub state_root_matches_local: Option<bool>,
}

/// v0.8: Aggregated mesh quality metrics — feeds sigil-top fleet panel.
#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct MeshHealth {
    /// How many peers we're connected to
    pub connected_peers: u32,
    /// Mesh quality: healthy / warming / empty
    pub quality: String,
    /// Estimated gossip message drop rate (0.0–1.0)
    pub estimated_drop_rate: f64,
    /// Average block propagation latency in milliseconds
    pub avg_block_latency_ms: f64,
    /// Blocks received via gossip in the last window
    pub blocks_received: u64,
    /// Total gossip messages processed
    pub messages_processed: u64,
    /// Fan-out derived from sqrt(peers)
    pub fan_out: u32,
    /// v0.8: Known peer heights — keyed by peer_id
    pub peer_heights: std::collections::HashMap<String, u64>,
    /// v0.8: Block propagation latency samples (last N blocks)
    pub recent_latencies_ms: Vec<f64>,
    /// 2026-09-07 (K-gauge v2): what each peer last said about ITS chain, keyed by peer_id,
    /// with the receiver's agreement verdicts. Pruned by [`PEER_VIEW_TTL_MS`].
    #[serde(default)]
    pub peer_views: std::collections::HashMap<String, PeerChainView>,
    /// This node's own chain view, refreshed on every heartbeat it publishes — the thing
    /// its peers are comparing against.
    #[serde(default)]
    pub local_view: Option<PeerChainView>,
}

impl MeshHealth {
    pub fn new() -> Self {
        Self { quality: "warming".into(), ..Default::default() }
    }
    /// Update quality string based on peer count
    pub fn update_quality(&mut self) {
        self.fan_out = (self.connected_peers as f64).sqrt().round() as u32;
        self.quality = if self.connected_peers >= 8 { "healthy".into() }
            else if self.connected_peers >= 2 { "warming".into() }
            else { "empty".into() };
    }
    /// Record what a peer said about its chain. Also fills `peer_heights` under the REAL
    /// peer_id (that map had only ever held the key `"last"`), and drops views — and their
    /// heights — not refreshed within [`PEER_VIEW_TTL_MS`] of this one.
    pub fn record_peer_view(&mut self, peer_id: &str, view: PeerChainView) {
        let now = view.seen_ms;
        self.peer_heights.insert(peer_id.to_string(), view.height);
        self.peer_views.insert(peer_id.to_string(), view);
        self.peer_views.retain(|_, v| now.saturating_sub(v.seen_ms) <= PEER_VIEW_TTL_MS);
        let live: std::collections::HashSet<String> = self.peer_views.keys().cloned().collect();
        self.peer_heights.retain(|k, _| k == "last" || live.contains(k));
    }

    /// Record a block propagation latency sample
    pub fn record_latency(&mut self, latency_ms: f64) {
        self.recent_latencies_ms.push(latency_ms);
        if self.recent_latencies_ms.len() > 20 {
            self.recent_latencies_ms.remove(0);
        }
        self.avg_block_latency_ms = self.recent_latencies_ms.iter().sum::<f64>()
            / self.recent_latencies_ms.len() as f64;
        self.blocks_received += 1;
    }
}

/// v0.31: load (or first-launch create-and-persist) a STABLE per-install identity token so the
/// derived libp2p peer-id stops rotating on every restart (the "caps at 3/4 peers" mesh-churn
/// root cause). Resolution order: `SIGIL_TOP_IDENTITY` env override → `$SIGIL_TOP_HOME/identity`
/// → `~/.sigil-top/identity` → temp dir. Returns (token, minted_this_launch, path).
fn sigil_install_id() -> (String, bool, std::path::PathBuf) {
    use std::path::PathBuf;
    let dir: PathBuf = std::env::var("SIGIL_TOP_HOME").ok().map(PathBuf::from)
        .or_else(|| std::env::var("HOME").ok().map(|h| PathBuf::from(h).join(".sigil-top")))
        .unwrap_or_else(std::env::temp_dir);
    let path = dir.join("identity");
    // explicit env override wins (operator pins an identity), but still report the path.
    if let Ok(v) = std::env::var("SIGIL_TOP_IDENTITY") {
        let v = v.trim().to_string();
        if !v.is_empty() { return (v, false, path); }
    }
    if let Ok(existing) = std::fs::read_to_string(&path) {
        let t = existing.trim().to_string();
        if !t.is_empty() { return (t, false, path); }
    }
    // First launch: mint a random 16-hex token from OS entropy (read_exact a FIXED 32 bytes —
    // NEVER fs::read the infinite /dev/urandom), with pid+nanos as a portable fallback. Persist.
    let mut rnd = [0u8; 32];
    if let Ok(mut f) = std::fs::File::open("/dev/urandom") {
        use std::io::Read; let _ = f.read_exact(&mut rnd);
    }
    let mut h = blake3::Hasher::new();
    h.update(&rnd);
    h.update(&std::process::id().to_le_bytes());
    if let Ok(d) = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH) {
        h.update(&d.as_nanos().to_le_bytes());
    }
    let token = h.finalize().to_hex()[..16].to_string();
    let _ = std::fs::create_dir_all(&dir);
    let _ = std::fs::write(&path, &token);
    (token, true, path)
}

// ── P2P multiaddr parsing helpers ──

/// Parse a multiaddr string like "/ip4/89.149.241.126/tcp/9003" into components.
pub fn parse_multiaddr(addr: &str) -> Option<(String, u16)> {
    let parts: Vec<&str> = addr.split('/').filter(|s| !s.is_empty()).collect();
    let mut ip = String::new();
    let mut port = 0u16;

    let mut i = 0;
    while i < parts.len() {
        match parts[i] {
            "ip4" | "ip6" | "dns4" | "dns6" => {
                if i + 1 < parts.len() {
                    ip = parts[i + 1].to_string();
                    i += 2;
                } else { break; }
            }
            "tcp" | "udp" => {
                if i + 1 < parts.len() {
                    port = parts[i + 1].parse().unwrap_or(0);
                    i += 2;
                } else { break; }
            }
            _ => { i += 1; }
        }
    }

    if ip.is_empty() { None } else { Some((ip, port)) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_network_manager_create() {
        let config = NetworkConfig {
            node_id: "test-node".into(),
            ..Default::default()
        };
        let nm = NetworkManager::new(config);
        assert!(!nm.is_running());
        assert_eq!(nm.peer_count(), 0);
    }

    #[test]
    fn test_parse_multiaddr() {
        let (ip, port) = parse_multiaddr("/ip4/89.149.241.126/tcp/9003").unwrap();
        assert_eq!(ip, "89.149.241.126");
        assert_eq!(port, 9003);
    }

    #[test]
    fn test_summary() {
        let config = NetworkConfig {
            node_id: "epsilon".into(),
            ..Default::default()
        };
        let nm = NetworkManager::new(config);
        let summary = nm.summary();
        assert_eq!(summary.node_id, "epsilon");
        assert!(!summary.started);
    }

    #[test]
    fn test_default_bootstrap_has_peers() {
        let config = NetworkConfig::default();
        assert!(!config.bootstrap_peers.is_empty(), "Default config must have bootstrap peers");
        assert!(config.bootstrap_peers.iter().any(|a| a.contains("89.149.241.126")), "Default bootstrap must include Epsilon");
        assert!(!config.bootstrap_peers.iter().any(|a| a.contains("5.79.79.158")), "Delta is gone; its address has a new owner");
    }

    #[test]
    fn test_split_bootstrap_env_accepts_common_separators() {
        let peers = split_bootstrap_env(" /ip4/1.1.1.1/tcp/1/p2p/a, /ip4/2.2.2.2/tcp/2/p2p/b\n/ip4/3.3.3.3/tcp/3/p2p/c ");
        assert_eq!(peers.len(), 3);
        assert_eq!(peers[0], "/ip4/1.1.1.1/tcp/1/p2p/a");
        assert_eq!(peers[2], "/ip4/3.3.3.3/tcp/3/p2p/c");
    }

    #[test]
    fn test_dedupe_bootstrap_peers_keeps_first_occurrence() {
        let peers = dedupe_bootstrap_peers(vec![
            "/ip4/1.1.1.1/tcp/1/p2p/a".into(),
            "/ip4/2.2.2.2/tcp/2/p2p/b".into(),
            "/ip4/1.1.1.1/tcp/1/p2p/a".into(),
        ]);
        assert_eq!(peers, vec![
            "/ip4/1.1.1.1/tcp/1/p2p/a".to_string(),
            "/ip4/2.2.2.2/tcp/2/p2p/b".to_string(),
        ]);
    }

    #[test]
    fn ip_host_collapses_direct_and_relay_to_one_machine() {
        // The bootstrap list carries BOTH the direct :9501 address and the :853
        // relay for the same machine. Endpoint-dedup sees two distinct entries and
        // used to dial both in parallel => two connections to one peer id => libp2p
        // prunes one => an in-flight backfill response dies with it. ip_host is what
        // lets the dial loop recognise them as the same host.
        let direct = "/ip4/89.149.241.126/tcp/9501";
        let relay = "/ip4/89.149.241.126/tcp/853";
        assert_eq!(ip_host(direct).as_deref(), Some("/ip4/89.149.241.126"));
        assert_eq!(ip_host(direct), ip_host(relay), "direct and relay must collapse to one host");

        // A DIFFERENT machine must stay distinct, or we would starve the mesh.
        let other = "/ip4/159.195.108.96/tcp/853";
        assert_ne!(ip_host(direct), ip_host(other));

        // ip6 works; non-ip transports yield nothing (never accidentally collapse).
        assert_eq!(ip_host("/ip6/::1/tcp/9501").as_deref(), Some("/ip6/::1"));
        assert_eq!(ip_host("/dns4/example.com/tcp/9501"), None);
        assert_eq!(ip_host("/ip4"), None);
    }

    #[test]
    fn test_sigil_relay853_fallback_is_configured() {
        assert!(SIGIL_RELAY853_BOOTSTRAP_PEERS
            .iter()
            .any(|(_, addr)| addr.contains("/tcp/853/") && addr.contains("/p2p/")));
    }
}

#[cfg(test)]
mod peer_view_tests {
    use super::{MeshHealth, PeerChainView, PEER_VIEW_TTL_MS};

    fn view(node: &str, height: u64, seen_ms: u64) -> PeerChainView {
        PeerChainView { node: node.into(), height, ts_ms: seen_ms, seen_ms, ..Default::default() }
    }

    #[test]
    fn record_fills_peer_heights_under_the_real_peer_id() {
        let mut h = MeshHealth::new();
        h.record_peer_view("12D3KooWpeerA", view("happysrv", 4_000_000, 1_000));
        assert_eq!(h.peer_heights.get("12D3KooWpeerA"), Some(&4_000_000));
        assert_eq!(h.peer_views["12D3KooWpeerA"].node, "happysrv");
        assert!(h.local_view.is_none());
    }

    #[test]
    fn stale_views_and_their_heights_are_pruned_but_last_survives() {
        let mut h = MeshHealth::new();
        h.peer_heights.insert("last".into(), 7); // the legacy key record_block_latency writes
        h.record_peer_view("old", view("old", 10, 1_000));
        h.record_peer_view("new", view("new", 20, 1_000 + PEER_VIEW_TTL_MS + 1));
        assert!(!h.peer_views.contains_key("old"));
        assert!(!h.peer_heights.contains_key("old"));
        assert_eq!(h.peer_heights.get("new"), Some(&20));
        assert_eq!(h.peer_heights.get("last"), Some(&7));
    }

    #[test]
    fn verdicts_default_to_unknown_not_false() {
        let v: PeerChainView = serde_json::from_str(r#"{"node":"x","height":5,"ts_ms":1,"seen_ms":2}"#).unwrap();
        assert_eq!(v.tip_matches_local, None);
        assert_eq!(v.state_root_matches_local, None);
        assert_eq!(v.tip_hash, None);
        let mh: MeshHealth = serde_json::from_str(r#"{"connected_peers":1,"quality":"warming","estimated_drop_rate":0.0,"avg_block_latency_ms":0.0,"blocks_received":0,"messages_processed":0,"fan_out":1,"peer_heights":{},"recent_latencies_ms":[]}"#).unwrap();
        assert!(mh.peer_views.is_empty() && mh.local_view.is_none(), "old serialized MeshHealth still deserializes");
    }
}
