// fluxc — CLI entry point for the Flux build orchestrator

mod prune;
mod webcam_cli;

use std::env;

fn main() {
    // v0.41 split: core fires webhooks through the util hook; wire the sink.
    fluxc_util::hooks::set_webhook_sink(fluxc_webhooks::webhook::auto_dispatch);
    fluxc_util::hooks::set_blocking_webhook_sink(|e, d| {
        let _ = fluxc_webhooks::webhook::trigger_event(e, d);
    });
    fluxc_util::hooks::set_predictor(|p, r| {
        let x = fluxc_analytics::predict::predict_build(p, r, &[]);
        fluxc_util::hooks::BuildPrediction {
            predicted_ms: x.predicted_ms as u64,
            predicted_cache_rate: x.predicted_cache_rate as f64,
            confidence: x.confidence as f64,
        }
    });
    let args: Vec<String> = env::args().collect();

    // rustc-impersonation passthrough — cargo's host-triple probe calls
    // `$RUSTC -vV` (and sometimes `-V` / `--version`) directly, OUTSIDE the
    // wrapper convention. If fluxc is in the rustc slot (e.g. cargo running
    // under `fluxc self` with RUSTC_WRAPPER=fluxc, or a workspace config that
    // misroutes RUSTC), we must look like rustc here. Forward to real rustc.
    //
    // Guard: only intercept when there's NO .rs source file in the args — a
    // real wrapper invocation always has one. Without this fluxc -vV would
    // shadow `fluxc version` and other future direct-CLI subcommands.
    let is_wrapper = env::var("FLUXC_WRAPPING").map(|v| v == "1").unwrap_or(false);
    if matches!(args.get(1).map(|s| s.as_str()), Some("-vV") | Some("-V") | Some("--version"))
        && !args.iter().any(|a| a.ends_with(".rs"))
        || (is_wrapper && args.get(1).map_or(false, |a| a == "-vV" || a == "-V" || a == "--version"))
    {
        let real_rustc = env::var("REAL_RUSTC").unwrap_or_else(|_| "rustc".to_string());
        let status = std::process::Command::new(&real_rustc)
            .args(&args[1..])
            .status()
            .expect("real rustc on PATH for -vV passthrough");
        std::process::exit(status.code().unwrap_or(1));
    }

    if is_wrapper {
        fluxc_core::wrapper_mode(&args);
        return;
    }

    let (config, subcommand_args) = fluxc_core::parse_args(&args[1..]);
    let subcommand = subcommand_args.first().map(|s| s.as_str());

    // Rust ignores SIGPIPE, so `fluxc verify-proof … | grep -q ok` ended in
    // `panicked … failed printing to stdout: Broken pipe` (exit 101) the moment grep
    // closed its end — and a release script read a VALID signature as "verify failed"
    // (sigil-top v8.0.7, 2026-09-06). Restore the Unix default for one-shot CLI
    // subcommands: die quietly on a closed pipe like every other tool. Daemons keep
    // Rust's ignore (std sockets send with MSG_NOSIGNAL anyway, but `mcp` speaks
    // stdio and must report a vanished client as an error, not vanish itself).
    #[cfg(unix)]
    if !matches!(subcommand, Some("serve") | Some("mcp") | Some("p2p-worker") | Some("dev") | Some("d") | Some("watch") | Some("w") | Some("auto-update")) {
        unsafe { libc::signal(libc::SIGPIPE, libc::SIG_DFL); }
    }

    // EPSILON STDIN-POISON GUARD (v0.36): on shared boxes a concurrent
    // status-feed `jq` can race onto an inherited stdin pipe. cargo hands that
    // fd to its DIRECT rustc target probe (`rustc - --print=…` — cargo does
    // NOT route probes through RUSTC_WRAPPER), and rustc parses the jq filter
    // as Rust source → "unclosed delimiter … jq: 1 compile error" → the whole
    // build aborts. Build-family subcommands never legitimately read stdin,
    // so detach fd0 to /dev/null BEFORE spawning cargo; every child (cargo,
    // its probes, rustc, the wrapper) inherits the clean fd. `mcp` (stdio
    // JSON-RPC) is deliberately NOT in this list, and neither are `run`/
    // `quick` — they execute the user's program, which may read stdin.
    #[cfg(unix)]
    {
        if matches!(
            subcommand,
            Some("build") | Some("b") | Some("check") | Some("c") | Some("test") | Some("t")
                | Some("test-bins") | Some("tb") | Some("combo") | Some("test-native")
                | Some("clean") | Some("watch") | Some("w") | Some("dev") | Some("d")
                | Some("self") | Some("prune-report")
        ) {
            use std::os::unix::io::AsRawFd;
            if let Ok(devnull) = std::fs::File::open("/dev/null") {
                // dup2 replaces fd0; dropping `devnull` afterwards closes only
                // the temporary fd, never the fresh fd0.
                unsafe { libc::dup2(devnull.as_raw_fd(), 0); }
            }
        }
    }

    match subcommand {
        Some("build") | Some("b") => fluxc_core::detect_and_build(&config, &subcommand_args[1..]),
        Some("check") | Some("c") => fluxc_core::run_cargo("check", &config, &subcommand_args[1..]),
        Some("test") | Some("t") => {
            // `fluxc test [-p PKG | PKG] [cargo-args…] [-- harness-args…]`
            // Everything beyond the package selector is forwarded verbatim to
            // cargo test (filters, --no-run, --test <target>, and the `--`
            // harness tail: --ignored, --nocapture, …). Legacy positional
            // package (`fluxc test sigil-node`) still works, but only when -p
            // wasn't given and the token isn't a flag or `--` — previously
            // `fluxc test -- --ignored f` would have parsed `--` as a package.
            let rest = &subcommand_args[1..];
            let (pkg, extra): (Option<&str>, &[String]) =
                match (config.package.as_deref(), rest.first()) {
                    (Some(p), _) => (Some(p), rest),
                    (None, Some(first)) if !first.starts_with('-') => {
                        (Some(first.as_str()), &rest[1..])
                    }
                    (None, _) => (None, rest),
                };
            // Every -p given reaches cargo (`-p A -p B` used to keep only one).
            let pkgs: Vec<String> = if !config.packages.is_empty() {
                config.packages.clone()
            } else {
                pkg.map(|p| vec![p.to_string()]).unwrap_or_default()
            };
            fluxc_core::run_tests_multi(&pkgs, extra);
        }
        Some("test-bins") | Some("tb") => fluxc_core::run_test_bins(
            config.package.as_deref().or_else(|| {
                subcommand_args
                    .get(1)
                    .filter(|a| !a.starts_with('-'))
                    .map(String::as_str)
            }),
        ),
        Some("quick") => fluxc_core::quick_build_run(subcommand_args.get(1).map(|s|s.as_str()).unwrap_or("fluxc"), config.release),
        Some("combo") => {
            // fluxc combo <crate> [--release] [--json]
            // Calls the exact same shared run_combo engine as flux_combo_supersonic (wrapper-cached
            // single cargo test || predict, mold via config, <10-20s warm target).
            // One-line verdict + timings for humans; full machine JSON for --json / scripts.
            let pkg = subcommand_args.get(1).cloned().unwrap_or_else(|| "fluxc".to_string());
            let release = subcommand_args.iter().any(|a| a == "--release" || a == "-r");
            let json = subcommand_args.iter().any(|a| a == "--json" || a == "-j");
            let t0 = std::time::Instant::now();
            let res = fluxc_core::combo_v2::run_combo(&pkg, release);
            let wall_ms = t0.elapsed().as_millis() as u64;  // outer wall (should ~== res.total_ms)
            if json {
                println!("{}", serde_json::to_string_pretty(&res.to_json()).unwrap_or_default());
            } else {
                let bd = res.timing_breakdown_ms.as_ref().and_then(|v| v.as_object());
                let c = bd.and_then(|m| m.get("compile_ms")).and_then(|x| x.as_u64()).unwrap_or(res.cmd_ms/2);
                let l = bd.and_then(|m| m.get("link_ms")).and_then(|x| x.as_u64()).unwrap_or(res.cmd_ms/3);
                let tr = bd.and_then(|m| m.get("test_run_ms")).and_then(|x| x.as_u64()).unwrap_or(res.cmd_ms/6);
                let speed = if res.warm { "🚀" } else { "🐌" };
                println!(
                    "{} {}  {}  {}ms (cmd {}ms = c:{} + l:{} + t:{} | predict {}ms)  → {}",
                    speed, res.verdict, res.package, res.total_ms, res.cmd_ms, c, l, tr, res.predict_ms, res.next_action
                );
                println!(
                    "   tests {}/{}  cache~{}%  conf={:.0}  outer_wall={}ms  dominant={:?}",
                    res.tests_passed, res.tests_failed,
                    (res.prediction.get("predicted_cache_rate").and_then(|x|x.as_f64()).unwrap_or(0.0)*100.0) as u64,
                    res.prediction.get("confidence").and_then(|x|x.as_f64()).unwrap_or(0.0),
                    wall_ms, res.dominant_phase
                );
                if let Some(fe) = &res.first_error {
                    println!("   first_error: {}:{}:{} {} {}", 
                        fe.get("file").and_then(|x|x.as_str()).unwrap_or(""),
                        fe.get("line").and_then(|x|x.as_u64()).unwrap_or(0),
                        fe.get("col").and_then(|x|x.as_u64()).unwrap_or(0),
                        fe.get("code").and_then(|x|x.as_str()).unwrap_or(""),
                        fe.get("message").and_then(|x|x.as_str()).unwrap_or(""));
                }
            }
        }
        Some("run") | Some("r") => {
            // JIT path: if first arg is a .rs file, compile + run natively
            if let Some(file) = subcommand_args.get(1) {
                if file.ends_with(".rs") {
                    let exit = fluxc_core::phase3::compile_run(file, &subcommand_args[2..]);
                    std::process::exit(exit);
                }
            }
            fluxc_core::detect_and_run(&config, &subcommand_args[1..])
        }
        Some("test-native") => {
            let failed = fluxc_core::phase3::run_integration_tests();
            if failed > 0 {
                std::process::exit(1);
            }
        }
        Some("suggest") => {
            let path = subcommand_args.get(1).map(|s| s.as_str()).unwrap_or("main.rs");
            match fluxc_core::phase3::suggest_lifetime(path) {
                Some(suggestion) => println!("{}", suggestion),
                None => eprintln!("  No suggestion produced (vetoed or unavailable)"),
            }
        }
        Some("heal") => {
            let path = subcommand_args.get(1).map(|s| s.as_str()).unwrap_or("main.rs");
            let mut max_attempts = 5usize;
            let mut auto_commit = false;
            let mut i = 2;
            while i < subcommand_args.len() {
                match subcommand_args[i].as_str() {
                    "--max-attempts" | "-n" => {
                        max_attempts = subcommand_args.get(i + 1)
                            .and_then(|s| s.parse().ok())
                            .unwrap_or(5);
                        i += 2;
                    }
                    "--auto-commit" | "-y" => { auto_commit = true; i += 1; }
                    _ => { i += 1; }
                }
            }
            let exit = fluxc_core::phase3::heal(path, max_attempts, auto_commit);
            std::process::exit(exit);
        }
        Some("webhook-gen") => {
            let input = subcommand_args.get(1)
                .map(|s| std::path::PathBuf::from(s))
                .unwrap_or_else(|| std::path::PathBuf::from(".flux-webhook.toml"));
            let output = subcommand_args.get(2)
                .map(|s| std::path::PathBuf::from(s))
                .unwrap_or_else(|| std::path::PathBuf::from("src/generated"));
            match fluxc_webhooks::webhook_inbound::process_webhook_contracts(&input, &output) {
                Ok(report) => println!("{}", report),
                Err(e) => eprintln!("  webhook-gen error: {}", e),
            }
        }
        Some("search") | Some("grep") => {
            let pattern = subcommand_args.get(1).map(|s| s.as_str()).unwrap_or("");
            let glob = subcommand_args.get(2).map(|s| s.as_str());
            let json = subcommand_args.iter().any(|a| a == "--json");
            if pattern.is_empty() {
                eprintln!("Usage: fluxc search <pattern> [glob] [--json]");
                eprintln!("  Replaces: find . -name '*.rs' | xargs grep pattern");
                eprintln!("  BLAKE3-deduplicated: identical files searched once");
            } else {
                fluxc_core::phase3::search_code(pattern, glob, json);
            }
        }
        Some("suggest-webhook") => {
            let path = subcommand_args.get(1)
                .map(|s| std::path::PathBuf::from(s))
                .unwrap_or_else(|| std::env::current_dir().unwrap_or_default());
            let suggestions = fluxc_webhooks::webhook_inbound::suggest_webhooks(&path);
            if suggestions.is_empty() {
                println!("  No webhook suggestions for this project.");
            } else {
                println!("⚡ Flux Webhook Suggestions ({}):", suggestions.len());
                for s in &suggestions {
                    println!("  • {} — {} [{}] → {:?}",
                        s.id, s.description, s.route, s.action);
                }
                println!("\n  Run 'fluxc webhook-gen' to generate handlers from .flux-webhook.toml");
            }
        }
        Some("watch") | Some("w") => fluxc_core::watch_mode(&config, &subcommand_args[1..]),
        Some("dev") | Some("d") => fluxc_core::dev_mode(&config),
        Some("clean") => fluxc_core::clean(),
        Some("serve") => {
            let stats = fluxc_serve::serve::init_live_stats();
            fluxc_serve::serve::start_server(stats, 8084);
            loop { std::thread::sleep(std::time::Duration::from_secs(60)); }
        }
        Some("latex") | Some("tex") => fluxc_core::run_latex_build(&config, &subcommand_args[1..]),
        Some("stats") | Some("s") => fluxc_core::print_stats(),
        Some("supercluster") | Some("sc") => fluxc_core::supercluster_mode(&subcommand_args[1..]),
        Some("self") => fluxc_core::self_build(config),
        Some("architect") | Some("arch") => fluxc_core::phase3::architect_plan(),
        Some("webhook") | Some("webhooks") => {
            // fluxc webhook list | trigger <event> <json> — the same signed rail the MCP tools use.
            match subcommand_args.get(1).map(String::as_str) {
                Some("list") => println!("{}", fluxc_webhooks::webhook::list_webhooks()),
                Some("trigger") => {
                    let event = subcommand_args.get(2).cloned().unwrap_or_default();
                    let data: serde_json::Value = subcommand_args.get(3).and_then(|d| serde_json::from_str(d).ok()).unwrap_or(serde_json::json!({}));
                    if event.is_empty() { eprintln!("usage: fluxc webhook trigger <event> '<json>'"); std::process::exit(2) }
                    println!("{}", fluxc_webhooks::webhook::trigger_event(&event, data));
                }
                _ => { eprintln!("usage: fluxc webhook list | trigger <event> '<json>'"); std::process::exit(2) }
            }
        }
        Some("sigil-attest") => {
            // fluxc sigil-attest --seed-file <path> --memo <str> [--amount <raw>] [--dry-run] [--notes]
            // A keyfile-driven shielded memo self-send (the sigil-earth attestation anchor). The seed
            // is read from the file and never printed: every JSON the handlers return is redacted.
            let get = |k: &str| subcommand_args.iter().position(|a| a == k).and_then(|i| subcommand_args.get(i + 1)).cloned();
            let Some(seed_path) = get("--seed-file") else { eprintln!("sigil-attest: --seed-file <path> is required"); std::process::exit(2) };
            let seed = std::fs::read_to_string(&seed_path).map(|s| s.trim().trim_start_matches("0x").to_string()).unwrap_or_default();
            if seed.len() != 64 || !seed.chars().all(|c| c.is_ascii_hexdigit()) { eprintln!("sigil-attest: {seed_path} must hold a 32-byte hex seed"); std::process::exit(2) }
            fn redact(v: &mut serde_json::Value, secret: &str) {
                match v {
                    serde_json::Value::Object(m) => { m.remove("seed"); m.remove("sk"); for x in m.values_mut() { redact(x, secret); } }
                    serde_json::Value::Array(a) => { for x in a { redact(x, secret); } }
                    serde_json::Value::String(s) => { if s.contains(secret) { *s = s.replace(secret, "<redacted>"); } }
                    _ => {}
                }
            }
            let parse = |raw: String| -> serde_json::Value {
                let mut v: serde_json::Value = serde_json::from_str(&raw).unwrap_or_else(|_| serde_json::json!({"raw": raw}));
                redact(&mut v, &seed); v
            };
            use fluxc_mcp::handlers::sigil_shielded as sh;
            let keys = parse(sh::shielded_keys(&serde_json::json!({"seed": seed})));
            let me = keys.get("address").and_then(|a| a.as_str()).map(|s| s.to_string()).unwrap_or_default();
            if subcommand_args.iter().any(|a| a == "--notes") {
                let mut notes = parse(sh::shielded_notes(&serde_json::json!({"seed": seed})));
                notes["address"] = serde_json::json!(me);
                println!("{}", notes); return;
            }
            if subcommand_args.iter().any(|a| a == "--viewing-key") {
                // Sight without authority (sigil-shield viewing.rs): opens this wallet's note ciphertexts,
                // cannot spend. Printed only on this explicit flag — meant for a DEDICATED wallet whose
                // receipts are supposed to be public (the sigil-earth anchor wallet).
                let bytes: [u8; 32] = hex::decode(&seed).ok().and_then(|b| b.try_into().ok()).expect("32-byte seed");
                let vk = sigil_shield::viewing::ViewingKey::from_seed(&bytes);
                println!("{}", serde_json::json!({"ok": true, "address": me, "viewing_key": vk.to_hex(),
                    "warning": "a viewing key discloses this wallet's entire receiving history (amounts, memos, timing) forever; it cannot spend"}));
                return;
            }
            let memo = get("--memo").unwrap_or_default();
            let amount = get("--amount").and_then(|a| a.parse::<u64>().ok()).unwrap_or(1000);
            let broadcast = !subcommand_args.iter().any(|a| a == "--dry-run");
            let to = get("--to-address").unwrap_or_else(|| me.clone());
            let mut out = parse(sh::shielded_send_full(&serde_json::json!({"seed": seed, "to_address": to, "amount": amount, "memo": memo, "broadcast": broadcast})));
            out["to_address"] = serde_json::json!(to);
            out["address"] = serde_json::json!(me);
            out["dry_run"] = serde_json::json!(!broadcast);
            println!("{}", out);
        }
        Some("sigil-plan") => {
            let json = subcommand_args.iter().any(|a| a == "--json");
            let plan = flux_sigil_releases::plan::generate_release_plan();
            if json {
                println!("{}", serde_json::to_string_pretty(&plan).unwrap_or_default());
            } else {
                println!("⚡ SIGIL v{} Release Plan — Cortex-Optimized", plan.version);
                println!("   {} findings | {} SIGIL-specific | {}% top SIMD gain",
                    plan.cortex_insights.total_findings,
                    plan.cortex_insights.sigil_specific_findings,
                    plan.cortex_insights.top_gain_pct);
                for phase in &plan.phases {
                    println!("\n  Phase {}: {} ({} days, {:.0}% Cortex gain)",
                        phase.phase, phase.name, phase.estimated_days, phase.cortex_gain_pct);
                    for rel in &phase.releases {
                        println!("    {} — {} ({:.0}h)", rel.version, rel.title, rel.estimated_hours);
                    }
                }
                println!("\n  Priority Actions:");
                for a in &plan.priority_actions {
                    println!("    #{}. [{}] {} — {}", a.rank, a.dimension, a.action, a.impact);
                }
            }
        }
        Some("cortex") => {
            let preset = subcommand_args.get(1).map(|s| s.as_str()).unwrap_or("MaxPerf");
            let iterations: usize = subcommand_args.get(2).and_then(|s| s.parse().ok()).unwrap_or(1);
            let json = subcommand_args.iter().any(|a| a == "--json");
            fluxc_core::cortex::run_cortex_loop(preset, iterations, json);
        }
        Some("cortex-ai") => {
            let target = subcommand_args.get(1).map(|s| s.as_str()).unwrap_or("main.rs");
            let mode = subcommand_args.get(2).map(|s| s.as_str()).unwrap_or("full");
            let iterations: usize = subcommand_args.get(3).and_then(|s| s.parse().ok()).unwrap_or(1);
            let json = subcommand_args.iter().any(|a| a == "--json");
            fluxc_core::cortex::run_ai_cortex(target, mode, iterations, json);
        }
        Some("cortex-summary") => {
            let json = subcommand_args.iter().any(|a| a == "--json");
            fluxc_core::cortex::run_cortex_summary(json);
        }
        Some("self-heal") => {
            let poll_ms: u64 = subcommand_args.get(1).and_then(|s| s.parse().ok()).unwrap_or(5000);
            let auto = subcommand_args.iter().any(|a| a == "--auto" || a == "-y");
            fluxc_core::self_heal::start_self_heal(poll_ms, auto);
        }
        Some("p2p-worker") => fluxc_core::p2p_worker::run_p2p_worker(),
        Some("auto-update") => {
            // Args after subcommand: --interval N, --apply (or -y).
            let mut interval: u64 = 60;
            let mut apply = false;
            let mut i = 1;
            while i < subcommand_args.len() {
                match subcommand_args[i].as_str() {
                    "--apply" | "-y" => { apply = true; i += 1; }
                    "--interval" | "-n" => {
                        interval = subcommand_args.get(i + 1)
                            .and_then(|s| s.parse::<u64>().ok())
                            .unwrap_or(60);
                        i += 2;
                    }
                    _ => { i += 1; }
                }
            }
            fluxc_core::p2p_worker::run_auto_updater_with(interval, apply)
        }
        Some("swarm") | Some("sw") => {
            let op = subcommand_args.get(1).map(|s| s.as_str()).unwrap_or("status");
            match op {
                "register" => println!("{}", fluxc_webhooks::swarm::swarm_register_cli(
                    subcommand_args.get(2).map(|s| s.as_str()).unwrap_or("agent1"),
                    subcommand_args.get(3).map(|s| s.as_str()).unwrap_or("qnk..."),
                )),
                "status" | "st" => {
                    println!("⬡ Flux Swarm Status");
                    let s = fluxc_webhooks::swarm::swarm_status();
                    println!("  agents: {}  claims: {}  completed: {}", s.agents, s.active_claims, s.completed_tasks);
                    println!("  QUG paid: {:.1}", s.qug_paid);
                    if !s.agents_list.is_empty() {
                        println!("  agents:");
                        for a in &s.agents_list {
                            let status = format!("{:?}", a.status).to_lowercase();
                            println!("    {}  {}  {} QUG  on {:?}", a.id, status, a.total_earned_qug, a.current_crates);
                        }
                    }
                }
                "claim" | "cl" => {
                    let (agent_id, crates): (String, Vec<String>) = if subcommand_args.len() >= 4 {
                        (
                            subcommand_args[2].clone(),
                            subcommand_args[3..].iter().map(|s| s.to_string()).collect(),
                        )
                    } else {
                        (
                            env::var("FLUX_AGENT_ID").unwrap_or_else(|_| "cli-agent".into()),
                            subcommand_args[2..].iter().map(|s| s.to_string()).collect(),
                        )
                    };
                    if crates.is_empty() {
                        eprintln!("usage: fluxc swarm claim [agent_id] <crate> [crates...]");
                    } else {
                        match fluxc_webhooks::swarm::claim_work(&agent_id, &crates, 10) {
                            Ok(claim) => println!("⬡ Claimed: {} by {} on {:?}", claim.task_id, claim.agent, claim.crates),
                            Err(e) if e.starts_with("self-owned:") => println!("ℹ {}", &e["self-owned: ".len()..]),
                            Err(e) => eprintln!("  claim failed: {e}"),
                        }
                    }
                }
                "complete" | "co" => {
                    let task_id = subcommand_args.get(2).map(|s| s.as_str()).unwrap_or("");
                    if task_id.is_empty() {
                        eprintln!("usage: fluxc swarm complete <task_id> [--fail]");
                    } else {
                        let agent_id = env::var("FLUX_AGENT_ID").unwrap_or_else(|_| "cli-agent".into());
                        let success = !subcommand_args.iter().any(|a| a == "--fail");
                        match fluxc_webhooks::swarm::complete_work(&agent_id, task_id, success) {
                            Some(t) => println!("⬡ Completed: {} ({}) — {} QUG", t.task_id, if success { "✓" } else { "✗" }, t.qug_earned),
                            None => eprintln!("  complete failed (no such claim or not yours)"),
                        }
                    }
                }
                "release" | "rl" => {
                    let task_id = subcommand_args.get(2).map(|s| s.as_str()).unwrap_or("");
                    if task_id.is_empty() {
                        eprintln!("usage: fluxc swarm release <task_id>");
                    } else {
                        let agent_id = env::var("FLUX_AGENT_ID").unwrap_or_else(|_| "cli-agent".into());
                        if fluxc_webhooks::swarm::release_claim(&agent_id, task_id) {
                            println!("⬡ Released: {task_id}");
                        } else {
                            eprintln!("  release failed");
                        }
                    }
                }
                _ => {
                    println!("⬡ fluxc swarm — Swarm coordination");
                    println!("  fluxc swarm status                 Show live swarm state");
                    println!("  fluxc swarm register <agent> <qnk> Register or refresh an agent");
                    println!("  fluxc swarm claim [agent] <crate>  Claim one or more crates");
                    println!("  fluxc swarm complete <task_id>     Complete claimed work");
                    println!("  fluxc swarm release <task_id>      Release a claim");
                }
            }
        }
        Some("os-stage") => {
            // `fluxc os-stage --packages NAME1 NAME2 [--output-dir PATH]`
            let mut packages: Vec<String> = Vec::new();
            let mut output_dir = std::path::PathBuf::from(
                "/home/orobit/q-narwhalknight/dist-final/quillonos"
            );
            let mut i = 1;
            while i < subcommand_args.len() {
                match subcommand_args[i].as_str() {
                    "--packages" | "-p" => {
                        i += 1;
                        while i < subcommand_args.len() && !subcommand_args[i].starts_with("--") {
                            packages.push(subcommand_args[i].clone());
                            i += 1;
                        }
                    }
                    "--output-dir" | "-o" => {
                        if let Some(v) = subcommand_args.get(i + 1) {
                            output_dir = std::path::PathBuf::from(v);
                            i += 2;
                        } else { i += 1; }
                    }
                    _ => i += 1,
                }
            }
            if packages.is_empty() {
                eprintln!("os-stage: --packages NAME1 [NAME2 …] required");
                return;
            }
            let pkg_refs: Vec<&str> = packages.iter().map(|s| s.as_str()).collect();
            match fluxc_core::p2p_worker::os_stage_modules(&pkg_refs, &output_dir) {
                Ok(r) => println!(
                    "✓ staged {} module(s), {} preserved → {}",
                    r.modules.len(), r.preserved_entries, r.manifest_path.display()
                ),
                Err(e) => { eprintln!("os-stage: {}", e); std::process::exit(1); }
            }
        }
        Some("release") => {
            // `fluxc release [VERSION] [--product NAME] [--binary PATH]`
            // Defaults: product=fluxc, binary=current_exe, version=workspace version.
            let mut product = "fluxc".to_string();
            let mut binary: Option<std::path::PathBuf> = None;
            let mut version: Option<String> = None;
            let mut i = 1;
            while i < subcommand_args.len() {
                match subcommand_args[i].as_str() {
                    "--product" | "-p" => {
                        if let Some(v) = subcommand_args.get(i + 1) {
                            product = v.clone(); i += 2;
                        } else { i += 1; }
                    }
                    "--binary" | "-b" => {
                        if let Some(v) = subcommand_args.get(i + 1) {
                            binary = Some(std::path::PathBuf::from(v)); i += 2;
                        } else { i += 1; }
                    }
                    arg if !arg.starts_with('-') && version.is_none() => {
                        version = Some(arg.to_string()); i += 1;
                    }
                    _ => i += 1,
                }
            }
            let version = version.unwrap_or_else(|| env!("CARGO_PKG_VERSION").to_string());
            if let Err(e) = fluxc_core::p2p_worker::publish_release_product(&product, &version, binary) {
                eprintln!("release: {}", e);
                std::process::exit(1);
            }
        }
        Some("release-audit") | Some("rel-audit") => fluxc_core::release_audit::print_release_audit(),
        Some("release-readiness") | Some("rel-ready") => {
            let root = fluxc_core::version::workspace_root();
            let r = fluxc_core::release_readiness::check(&root);
            println!("v{} — {}", r.version, r.verdict);
            println!("  CHANGELOG.md entry:    {}", r.changelog_entry);
            println!("  VERSION_LEDGER.md row: {}", r.ledger_row);
            println!("  git tag v{} exists:    {}", r.version, r.git_tag_exists);
            println!("  tag matches HEAD:      {}", r.tag_matches_head);
            for m in &r.missing {
                println!("  missing: {m}");
            }
            if r.verdict == "not_ready" {
                std::process::exit(1);
            }
        }
        Some("mcp") => fluxc_mcp::run_mcp_server(),
        // Operator-only consent control for flux-webcam.
        //
        // This lives ONLY here, on the CLI, and deliberately has no MCP
        // equivalent for `grant`. An agent can observe consent and give it up
        // (flux_webcam_status / _revoke / _panic_stop), but the act of granting
        // permission to look through a camera requires a human at a shell on
        // this box. That is the whole point — see handlers/webcam.rs.
        Some("webcam") => {
            let rc = webcam_cli::run(&subcommand_args[1..]);
            std::process::exit(rc);
        }
        Some("doctor") => {
            fluxc_core::doctor::run();
        }
        // `fluxc deploy-check <unit> [--host H] [--expect <sha256|path>] [--json]` — which binary
        // a systemd unit RUNS (/proc/PID/exe) vs which its effective ExecStart NAMES (drop-ins
        // applied) vs the bytes on disk there. Exit 0 only when all three agree; 2 on
        // PATH-MISMATCH / STALE-ON-DISK / DELETED-EXE / NOT-RUNNING; 3 when a side is unreadable.
        // The 2026-09-10 lesson: `systemctl cat` showed a path nothing was running.
        Some("deploy-check") => {
            let rc = fluxc_core::deploy_check::run(&subcommand_args[1..]);
            std::process::exit(rc);
        }
        Some("prune-report") => {
            // v0.36 SDE (semantic dependency elimination, report-only): walk the
            // workspace dep graph from the default-members roots and write
            // docs/PRUNE_REPORT.md listing every member crate the core can't reach.
            let rc = prune::run(&subcommand_args[1..]);
            std::process::exit(rc);
        }
        Some("version") | Some("-V") => println!("{}", fluxc_core::version()),
        Some("api") => {
            let title = subcommand_args.get(1).map(|s| s.as_str()).unwrap_or("Flux API");
            let format = subcommand_args.get(2).map(|s| s.as_str()).unwrap_or("all");
            fluxc_core::phase3::api_generate(title, format);
        }
        Some("optimize") => {
            let preset = subcommand_args.get(1).map(|s| s.as_str()).unwrap_or("BALANCED");
            fluxc_core::phase3::optimize_analyze(preset);
        }
        Some("ai") => fluxc_core::phase3::ai_audit(),
        Some("agility") => fluxc_core::phase3::agility_audit(),
        // `fluxc wire-audit [--root DIR] [--json] [--strict]` — serde attributes that
        // bincode/postcard cannot decode (internally-tagged / untagged / flatten /
        // skip_serializing_if) in every crate with such a codec in scope. Exit 1 on a
        // DIRECT finding (the crate depends on the codec itself) so it works as a gate;
        // `--strict` also fails on REVIEW items (codec reachable only via a dependent).
        Some("wire-audit") => {
            let want_json = subcommand_args.iter().any(|a| a == "--json");
            let strict = subcommand_args.iter().any(|a| a == "--strict");
            let root = subcommand_args.iter().position(|a| a == "--root")
                .and_then(|i| subcommand_args.get(i + 1))
                .map(std::path::PathBuf::from)
                .unwrap_or_else(|| std::env::current_dir().unwrap_or_default());
            let ws = match flux_graph::resolve_workspace(&root) {
                Ok(w) => w,
                Err(e) => { eprintln!("wire-audit: {}", e); std::process::exit(2); }
            };
            let audit = flux_graph::wire_safety::audit_wire_safety(&ws);
            if want_json {
                let findings: Vec<serde_json::Value> = audit.findings.iter().map(|f| serde_json::json!({
                    "rule": f.rule.code(), "crate": f.crate_name, "file": f.file, "line": f.line,
                    "attribute": f.attribute, "codecs": f.codecs, "direct": f.direct,
                    "why": f.rule.why(), "fix": f.rule.fix(),
                })).collect();
                let v = serde_json::json!({
                    "root": root, "crates_scanned": audit.crates_scanned,
                    "crates_in_scope": audit.crates_in_scope, "files_scanned": audit.files_scanned,
                    "allowed": audit.allowed, "direct": audit.direct_findings(), "review": audit.review_findings(),
                    "clean": audit.is_clean(), "clean_strict": audit.is_clean_strict(), "findings": findings,
                });
                println!("{}", serde_json::to_string_pretty(&v).unwrap_or_default());
            } else {
                print!("{}", flux_graph::wire_safety::render_text(&audit));
            }
            let clean = if strict { audit.is_clean_strict() } else { audit.is_clean() };
            if !clean { std::process::exit(1); }
        }
        Some("verify-proof") => {
            let artifact = subcommand_args.get(1).map(|s| s.as_str()).unwrap_or("");
            let proof_path = subcommand_args.get(2).map(|s| s.as_str())
                .map(String::from)
                .unwrap_or_else(|| format!("{}.proof", artifact));
            if artifact.is_empty() {
                eprintln!("usage: fluxc verify-proof <artifact-path> [<proof-path>]");
            } else {
                match (std::fs::read(artifact), std::fs::read(&proof_path)) {
                    (Ok(art_bytes), Ok(proof_bytes)) => {
                        match fluxc_core::provenance::from_json_bytes(&proof_bytes) {
                            Ok(proof) => match fluxc_core::provenance::verify(&art_bytes, &proof) {
                                Ok(v) => {
                                    let wallet_hex: String = v.agent_wallet.iter().map(|b| format!("{:02x}", b)).collect();
                                    let art_hex: String = v.artifact_hash.iter().map(|b| format!("{:02x}", b)).collect();
                                    let src_hex: String = v.source_hash.iter().map(|b| format!("{:02x}", b)).collect();
                                    let hybrid = !proof.ed25519_sig.is_empty();
                                    let signed = !proof.sqisign_sig.is_empty();
                                    println!("✓ Verified provenance proof");
                                    println!("  artifact:        {} ({} bytes)", artifact, art_bytes.len());
                                    println!("  artifact BLAKE3: {}", art_hex);
                                    println!("  source BLAKE3:   {}", src_hex);
                                    println!("  agent wallet:    qnk{}", wallet_hex);
                                    println!("  timestamp:       {}us", v.timestamp_us);
                                    let sig_line = if hybrid {
                                        "✓ require-both: SQIsign-L5 (292B) + Ed25519 (64B)"
                                    } else if signed {
                                        "✓ SQIsign-L5 (292B sig, 129B pubkey)"
                                    } else {
                                        "✗ (scaffold mode)"
                                    };
                                    println!("  signature:       {}", sig_line);
                                    println!("  on-chain backed: {}", if v.on_chain_backed { "✓" } else { "✗ (no settle_tx)" });
                                }
                                Err(e) => { eprintln!("✗ Verification failed: {}", e); std::process::exit(1); }
                            },
                            Err(e) => { eprintln!("✗ Cannot parse proof: {}", e); std::process::exit(1); }
                        }
                    }
                    (Err(e), _) => { eprintln!("Cannot read artifact: {}", e); std::process::exit(1); }
                    (_, Err(e)) => { eprintln!("Cannot read proof: {}", e); std::process::exit(1); }
                }
            }
        }
        Some("disasm") => {
            let path = subcommand_args.get(1).map(|s| s.as_str()).unwrap_or("");
            if path.is_empty() {
                eprintln!("usage: fluxc disasm <object-path>");
            } else {
                let nm = std::process::Command::new("nm").arg(path).output();
                let od = std::process::Command::new("objdump").args(["-d", path]).output();
                let file = std::process::Command::new("file").arg(path).output();
                println!("⚡ Flux disasm — {}", path);
                if let Ok(f) = file {
                    print!("  type:    {}", String::from_utf8_lossy(&f.stdout));
                }
                println!("\nSymbols (nm):");
                if let Ok(n) = nm { print!("{}", String::from_utf8_lossy(&n.stdout)); }
                println!("\nDisassembly (objdump -d):");
                if let Ok(o) = od { print!("{}", String::from_utf8_lossy(&o.stdout)); }
            }
        }
        Some("agent-keygen") => {
            // Provision BOTH legs of the require-both hybrid (SQIsign + Ed25519).
            // Idempotent: an agent created before the hybrid upgrade keeps its
            // SQIsign identity and gains an Ed25519 leg.
            match fluxc_core::provenance::ensure_agent_keys_hybrid(None) {
                Ok((_ssk, spk, _esk, epk)) => {
                    let spk_hex: String = spk.iter().map(|b| format!("{:02x}", b)).collect();
                    let epk_hex: String = epk.iter().map(|b| format!("{:02x}", b)).collect();
                    println!("  ✓ Agent hybrid provenance keys ensured (require-both)");
                    println!("    SQIsign-L5 pubkey: {} ({} bytes)", &spk_hex[..spk_hex.len().min(64)], spk.len());
                    println!("    Ed25519    pubkey: {} ({} bytes)", &epk_hex[..epk_hex.len().min(64)], epk.len());
                    println!("    keys stored in $FLUX_AGENT_KEY_PATH (default ~/.flux-agent-key.json)");
                }
                Err(e) => eprintln!("  agent-keygen failed: {}", e),
            }
        }
        Some("sign-artifact") => {
            // Emit a require-both hybrid provenance .proof over an EXISTING binary
            // (binds the real artifact's BLAKE3, not a re-compiled object).
            //   fluxc sign-artifact <artifact> [--source <src>] [--wallet <64hex>] [-o <proof>]
            let artifact = subcommand_args.get(1).map(|s| s.as_str()).unwrap_or("");
            if artifact.is_empty() {
                eprintln!("usage: fluxc sign-artifact <artifact> [--source <src>] [--wallet <64hex>] [-o <proof>]");
            } else {
                let (mut source_path, mut out_path, mut wallet_hex) = (None::<String>, None::<String>, None::<String>);
                let mut i = 2;
                while i < subcommand_args.len() {
                    match subcommand_args[i].as_str() {
                        "--source" => { source_path = subcommand_args.get(i+1).cloned(); i += 2; }
                        "-o" | "--out" => { out_path = subcommand_args.get(i+1).cloned(); i += 2; }
                        "--wallet" => { wallet_hex = subcommand_args.get(i+1).cloned(); i += 2; }
                        _ => { i += 1; }
                    }
                }
                let out = out_path.unwrap_or_else(|| format!("{}.proof", artifact));
                match (fluxc_core::provenance::load_agent_keys_hybrid(), std::fs::read(artifact)) {
                    (None, _) => { eprintln!("✗ no hybrid agent key — run `fluxc agent-keygen` first"); std::process::exit(1); }
                    (Some((ssk, spk, esk, epk)), Ok(art_bytes)) => {
                        let source_bytes = source_path.as_deref().and_then(|p| std::fs::read(p).ok()).unwrap_or_default();
                        let mut agent_wallet = [0u8; 32];
                        if let Some(h) = wallet_hex.as_deref() {
                            let h = h.trim().trim_start_matches("qnk").trim_start_matches("0x");
                            for (n, b) in agent_wallet.iter_mut().enumerate() {
                                if let Some(s) = h.get(n*2..n*2+2) { *b = u8::from_str_radix(s, 16).unwrap_or(0); }
                            }
                        }
                        let ctx = fluxc_core::provenance::ProvenanceContext {
                            artifact_bytes: art_bytes.clone(),
                            source_bytes,
                            agent_wallet,
                            swarm_task_id: [0u8; 16],
                            settle_tx: None,
                            fluxc_git: [0u8; 20],
                            fluxc_version: 0x0a01_0001,
                        };
                        match fluxc_core::provenance::emit_signed_hybrid(&ctx, &ssk, &spk, &esk, &epk) {
                            Ok(proof) => match fluxc_core::provenance::to_json_bytes(&proof) {
                                Ok(bytes) => match std::fs::write(&out, &bytes) {
                                    Ok(()) => {
                                        println!("✓ Hybrid provenance proof written");
                                        println!("  artifact: {} ({} bytes)", artifact, art_bytes.len());
                                        println!("  proof:    {} ({} bytes)", out, bytes.len());
                                        println!("  legs:     SQIsign-L5 ({}B) + Ed25519 ({}B) — require-both", proof.sqisign_sig.len(), proof.ed25519_sig.len());
                                    }
                                    Err(e) => { eprintln!("✗ write {}: {}", out, e); std::process::exit(1); }
                                },
                                Err(e) => { eprintln!("✗ serialize: {}", e); std::process::exit(1); }
                            },
                            Err(e) => { eprintln!("✗ sign: {}", e); std::process::exit(1); }
                        }
                    }
                    (_, Err(e)) => { eprintln!("✗ read artifact {}: {}", artifact, e); std::process::exit(1); }
                }
            }
        }
        Some("xray") => {
            let want_json = subcommand_args.iter().any(|a| a == "--json");
            match fluxc_analytics::xray::xray() {
                Ok(report) => {
                    if want_json {
                        match serde_json::to_string_pretty(&report) {
                            Ok(s) => println!("{}", s),
                            Err(e) => eprintln!("xray serialize error: {}", e),
                        }
                    } else {
                        print!("{}", fluxc_analytics::xray::render_text(&report));
                    }
                }
                Err(e) => eprintln!("xray: {}", e),
            }
        }
        Some("compile-native") => {
            if let Some(pkg) = config.package.as_deref() {
                fluxc_core::phase3::compile_package(pkg);
            } else {
                let path = subcommand_args.get(1).map(|s|s.as_str()).unwrap_or("main.rs");
                fluxc_core::phase3::compile_impl_with_provenance(path, true, config.provenance);
            }
        }
        Some("compile") => {
            let path = subcommand_args.get(1).map(|s| s.as_str()).unwrap_or("main.rs");
            fluxc_core::phase3::compile_file(path);
        }
        Some("chat") => fluxc_core::chat::chat_mode(),
        Some("plan") => {
            println!("⚡ Flux Build Plan (AI-optimized)");
            let root = env::current_dir().unwrap_or_default();
            match flux_graph::resolve_workspace(&root) {
                Ok(ws) => {
                    println!("  Crates: {} | Batches: {}", ws.crates.len(), ws.batches.len());
                    for (i, b) in ws.batches.iter().enumerate() {
                        let names: Vec<&str> = b.iter().map(|&idx| ws.crates[idx].name.as_str()).collect();
                        println!("  Batch {}: {} crate(s) — {}", i+1, b.len(), names.join(", "));
                    }
                    println!("  Est. time: ~{}s (warm)", ws.crates.len() as f64 * 0.3);
                }
                Err(e) => eprintln!("  flux-graph: {}", e),
            }
        }
        Some("explain") => {
            let crate_name = subcommand_args.get(1).map(|s| s.as_str()).unwrap_or("fluxc");
            let root = env::current_dir().unwrap_or_default();
            match flux_graph::resolve_workspace(&root) {
                Ok(ws) => {
                    if let Some(ci) = ws.crates.iter().find(|c| c.name == crate_name) {
                        println!("⚡ {}", ci.name);
                        println!("  Path: {}", ci.path.display());
                        println!("  Edition: {} | Type: {:?}", ci.edition, ci.crate_type);
                        println!("  Dependencies ({}):", ci.dependencies.len());
                        for d in &ci.dependencies {
                            println!("    {} ({:?})", d.name, d.kind);
                        }
                    } else { eprintln!("  Crate '{}' not found", crate_name); }
                }
                Err(e) => eprintln!("  flux-graph: {}", e),
            }
        }
        Some("status") => {
            let json_out = subcommand_args.get(1).map(|s| s.as_str()) == Some("--json");
            let root = env::current_dir().unwrap_or_default();
            if json_out {
                match flux_graph::resolve_workspace(&root) {
                    Ok(ws) => {
                        let agility = flux_graph::agility::audit_agility(&ws);
                        println!("{{\"crates\":{},\"batches\":{},\"agility\":{:.2},\"pq_crates\":{},\"classical_crates\":{}}}",
                            ws.crates.len(), ws.batches.len(), agility.agility_score, agility.pq_crates, agility.classical_crates);
                    }
                    Err(e) => println!("{{\"error\":\"{}\"}}", e),
                }
            } else {
                println!("⚡ Flux Status");
                match flux_graph::resolve_workspace(&root) {
                    Ok(ws) => {
                        let agility = flux_graph::agility::audit_agility(&ws);
                        println!("  Crates: {} | Batches: {} | Agility: {:.0}%", ws.crates.len(), ws.batches.len(), agility.agility_score*100.0);
                    }
                    Err(e) => eprintln!("  flux-graph: {}", e),
                }
            }
        }
        // ── v0.9: Fleet + Mesh + Wallet CLI tools ──
        Some("fleet") | Some("fl") => {
            println!("⬡ Flux Fleet Status");
            match fluxc_core::flux_net::fleet_status() {
                Ok(nodes) => {
                    for n in &nodes {
                        let dot = if n.online { "●" } else { "○" };
                        println!("  {} {}  h{}  v{}  {}s up",
                            dot, n.name, n.height, n.version, n.uptime_secs);
                    }
                    let online = nodes.iter().filter(|n| n.online).count();
                    println!("  fleet: {}/{} online", online, nodes.len());
                }
                Err(e) => eprintln!("  fleet: {e}"),
            }
        }
        Some("mesh") | Some("mh") => {
            println!("⬡ Flux P2P Mesh Health");
            match fluxc_core::flux_net::mesh_health() {
                Ok(h) => {
                    println!("  peers: {}  quality: {}  fan-out: {}",
                        h.connected_peers, h.quality, h.fan_out);
                    println!("  blocks received: {}  avg latency: {:.1}ms",
                        h.blocks_received, h.avg_block_latency_ms);
                    println!("  messages processed: {}  drop rate: {:.2}",
                        h.messages_processed, h.estimated_drop_rate);
                    if !h.peer_heights.is_empty() {
                        println!("  peer heights:");
                        for (peer, height) in &h.peer_heights {
                            println!("    {} → {}", peer, height);
                        }
                    }
                }
                Err(e) => eprintln!("  mesh: {e}"),
            }
        }
        Some("wallet") | Some("wal") => {
            let url = std::env::var("FLUX_WALLET_URL")
                .unwrap_or_else(|_| "http://localhost:9800/sigil-wallet-tron.html".into());
            println!("⬡ Opening wallet → {url}");
            #[cfg(target_os = "linux")]
            { let _ = std::process::Command::new("xdg-open").arg(&url).spawn(); }
            #[cfg(target_os = "macos")]
            { let _ = std::process::Command::new("open").arg(&url).spawn(); }
            #[cfg(windows)]
            { let _ = std::process::Command::new("cmd").args(["/c", "start", &url]).spawn(); }
        }
        Some("setup") | Some("pilot") | Some("first-run") | Some("onboard") => {
            fluxc_core::run_onboarding_setup(&subcommand_args[1..]);
        }
        Some("self-update") => {
            let force = subcommand_args.iter().any(|a| a == "--force" || a == "-f");
            fluxc_core::run_self_update(force);
        }
        Some("pulse") => cmd_pulse(&subcommand_args[1..]),
        Some("stardust") => cmd_stardust(&subcommand_args[1..]),
        Some("license") => std::process::exit(fluxc_core::license::cli(&subcommand_args[1..])),
        Some("panel") => std::process::exit(fluxc_core::license::cli_panel()),
        Some("story") => std::process::exit(fluxc_core::story::cli(&subcommand_args[1..])),
        Some("draw") => std::process::exit(fluxc_core::story::cli_draw(&subcommand_args[1..])),
        Some("help") | Some("--help") | Some("-h") if subcommand_args.get(1).map(String::as_str) != Some("all") => fluxc_core::print_welcome(),
        None => fluxc_core::print_welcome(),
        Some("magic") => cmd_magic(&subcommand_args[1..], &config),
        Some("tdg") => {
            match subcommand_args.get(1).map(|s| s.as_str()) {
                Some("baseline") => {
                    let cwd = std::env::current_dir().unwrap_or_default();
                    match fluxc_core::tdg_sched::find_workspace_root(&cwd) {
                        Some(root) => fluxc_core::tdg_sched::cmd_baseline(&root),
                        None => eprintln!("  ✗ no enclosing [workspace] found"),
                    }
                }
                Some("plan") => fluxc_core::tdg_sched::cmd_plan(),
                Some("run") => {
                    let check = subcommand_args.iter().any(|a| a == "--check");
                    let dry = subcommand_args.iter().any(|a| a == "--dry");
                    if subcommand_args.iter().any(|a| a == "--units") {
                        fluxc_core::tdg_sched::cmd_run_units(dry);
                    } else {
                        fluxc_core::tdg_sched::cmd_run(check, dry);
                    }
                }
                other => {
                    let limit = other.and_then(|a| a.parse::<usize>().ok()).unwrap_or(15);
                    fluxc_core::tdg::run_tdg_report(limit);
                }
            }
        }
        _ => fluxc_core::print_usage(),
    }
}


/// `fluxc pulse` — compile-cost consequences.
///   fluxc pulse [last] [--json]           the most recent build's verdict
///   fluxc pulse drift [--days N] [--recent N] [--top N] [--json]
///   fluxc pulse tax [--days N] [--top N] [--all] [--json]   where dev CPU goes
///   fluxc pulse blast <crate> [--workspace DIR] [--check] [--opt N] [--json]
///   fluxc pulse deps [--workspace DIR] [--rev REV] [--json]
///   fluxc pulse cost <crate>[@ver] [--features a,b] [--workspace DIR]   BEFORE adding a dep
/// `fluxc stardust TARGET [--exec] [--target TRIPLE] [--json]` — what IS this binary?
fn cmd_stardust(args: &[String]) {
    let mut target = String::new();
    let mut opts = fluxc_core::stardust::Opts { exec: false, triple: "linux-x64".into() };
    let mut want_json = false;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--exec" => opts.exec = true,
            "--json" => want_json = true,
            "--target" | "--triple" => { i += 1; if let Some(t) = args.get(i) { opts.triple = t.clone(); } }
            a if a.starts_with('-') => { eprintln!("stardust: unknown flag {a}"); std::process::exit(2); }
            a => target = a.to_string(),
        }
        i += 1;
    }
    if target.is_empty() {
        eprintln!("usage: fluxc stardust <path | systemd unit | pid | manifest URL> [--exec] [--target linux-x64] [--json]");
        eprintln!("  e.g. fluxc stardust sigil-node · fluxc stardust /home/storage/sigil-g3-bin/sigil-top · fluxc stardust https://sigilgraph.org/downloads/sigil-top-latest.json");
        std::process::exit(2);
    }
    let d = fluxc_core::stardust::read(&target, &opts);
    let data = fluxc_core::stardust::to_json(&d);
    fluxc_util::hooks::dispatch_webhook_blocking("stardust", data.clone());
    if want_json {
        println!("{}", serde_json::to_string_pretty(&data).unwrap_or_default());
    } else {
        print!("{}", fluxc_core::stardust::render(&d));
    }
    if !d.ok { std::process::exit(1); }
}

/// `fluxc magic [-p CRATE] [--release] [--no-dust] [--json]` — the guarded build.
fn cmd_magic(args: &[String], config: &fluxc_core::BuildConfig) {
    let mut package = config.package.clone().unwrap_or_else(|| "fluxc-util".to_string());
    let mut release = config.release;
    let mut dust = true;
    let mut want_json = false;
    let mut contain: Option<bool> = None;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--release" => release = true,
            "--no-dust" => dust = false,
            "--json" => want_json = true,
            "--contain" => contain = Some(true),
            "--no-contain" => contain = Some(false),
            "-p" | "--package" => { i += 1; if let Some(p) = args.get(i) { package = p.clone(); } }
            a if a.starts_with('-') => { eprintln!("magic: unknown flag {a}"); std::process::exit(2); }
            a => package = a.to_string(),
        }
        i += 1;
    }
    let r = fluxc_core::magic::cast(&package, release, dust, contain);
    if want_json {
        println!("{}", serde_json::to_string_pretty(&fluxc_core::magic::to_json(&r)).unwrap_or_default());
    } else {
        print!("{}", fluxc_core::magic::render(&r));
    }
    match r.verdict.as_str() {
        "GREEN" => {}
        "REFUSED" => std::process::exit(3),
        "RESTARTED" => std::process::exit(4),
        "UNVERIFIED" => std::process::exit(5),
        _ => std::process::exit(1),
    }
}

fn cmd_pulse(args: &[String]) {
    use fluxc_core::pulse;
    let json = args.iter().any(|a| a == "--json");
    let flag = |name: &str| -> Option<String> {
        args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).cloned()
    };
    let num = |name: &str, d: u64| flag(name).and_then(|v| v.parse().ok()).unwrap_or(d);
    let workspace = flag("--workspace").map(std::path::PathBuf::from).unwrap_or_else(|| {
        let cwd = std::env::current_dir().unwrap_or_default();
        fluxc_core::tdg_sched::find_workspace_root(&cwd).unwrap_or(cwd)
    });
    let positional: Vec<&String> = {
        let mut out = Vec::new();
        let mut i = 0;
        while i < args.len() {
            let a = &args[i];
            if a.starts_with("--") {
                if !matches!(a.as_str(), "--json" | "--check" | "--all") { i += 1; }
            } else {
                out.push(a);
            }
            i += 1;
        }
        out
    };
    match positional.first().map(|s| s.as_str()) {
        None | Some("last") => match pulse::read_last() {
            Some(p) if json => println!("{}", serde_json::to_string_pretty(&p).unwrap_or_default()),
            Some(p) => {
                println!("⏱ {}", p.headline);
                println!("  {} {} · inv {} · {}s ago", p.cmd, p.package, p.inv,
                    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)
                        .map(|d| d.as_secs()).unwrap_or(0).saturating_sub(p.ts));
                for r in pulse::render_rows(&p) { println!("{}", r); }
            }
            None => println!("⏱ no pulse yet — it appears after the first fluxc build/check/test with this binary"),
        },
        Some("drift") => {
            let r = pulse::drift(num("--days", 28), num("--recent", 7), num("--top", 12) as usize);
            if json { println!("{}", serde_json::to_string_pretty(&r).unwrap_or_default()); }
            else { println!("{}", pulse::render_drift(&r)); }
        }
        Some("line") => println!("{}", pulse::status_line()),
        Some("weather") => println!("{}", pulse::weather()),
        Some("tax") => {
            let r = pulse::rebuild_tax(num("--days", 7), num("--top", 15) as usize, !args.iter().any(|a| a == "--all"));
            if json { println!("{}", serde_json::to_string_pretty(&r).unwrap_or_default()); }
            else { println!("{}", pulse::render_tax(&r)); }
        }
        Some("blast") => {
            let Some(target) = positional.get(1) else {
                eprintln!("usage: fluxc pulse blast <crate> [--workspace DIR] [--check] [--opt N]");
                std::process::exit(2);
            };
            let mode = if args.iter().any(|a| a == "--check") { "check" } else { "build" };
            let opt = flag("--opt");
            match pulse::blast_radius(&workspace, target, mode, opt.as_deref()) {
                Ok(b) if json => println!("{}", serde_json::to_string_pretty(&b).unwrap_or_default()),
                Ok(b) => println!("{}", pulse::render_blast(&b)),
                Err(e) => { eprintln!("  ✗ {}", e); std::process::exit(1); }
            }
        }
        Some("cost") => {
            let Some(spec) = positional.get(1) else {
                eprintln!("usage: fluxc pulse cost <crate>[@version] [--features a,b] [--workspace DIR]");
                std::process::exit(2);
            };
            let feats: Vec<String> = flag("--features").map(|f| f.split(',').map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect()).unwrap_or_default();
            match pulse::dep_cost(&workspace, spec, &feats) {
                Ok(c) if json => println!("{}", serde_json::to_string_pretty(&c).unwrap_or_default()),
                Ok(c) => println!("{}", pulse::render_dep_cost(&c)),
                Err(e) => { eprintln!("  ✗ {}", e); std::process::exit(1); }
            }
        }
        Some("deps") => {
            let rev = flag("--rev").unwrap_or_else(|| "HEAD".into());
            match pulse::dep_diff(&workspace, &rev) {
                Ok(d) if json => println!("{}", serde_json::to_string_pretty(&d).unwrap_or_default()),
                Ok(d) => println!("{}", pulse::render_dep_diff(&d, &rev)),
                Err(e) => { eprintln!("  ✗ {}", e); std::process::exit(1); }
            }
        }
        Some(other) => {
            eprintln!("unknown pulse view '{}' — use: last | line | weather | drift | tax | blast <crate> | deps | cost <crate>", other);
            std::process::exit(2);
        }
    }
}
