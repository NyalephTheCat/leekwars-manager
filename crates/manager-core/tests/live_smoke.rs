//! Read-only smoke test against leekwars.com, across every account with a key.
//!
//! Runs only with `LW_LIVE_SMOKE=1` (never in CI). Tokens come from `LW_ENV_FILE` (default:
//! the umbrella's `.env`) and the process environment. The manager is read-only, uses an
//! in-memory secret store (the keyring is not touched) and a temporary directory; plans are
//! dry runs. Prints counts and ids only, never a token.
//!
//! ```sh
//! LW_LIVE_SMOKE=1 cargo test -p manager-core --features lab --test live_smoke -- --nocapture
//! ```

use std::path::PathBuf;
use std::sync::Arc;

use manager_core::scope::{ENDPOINT_SCOPES, Scope};
use manager_core::secrets::MemoryStore;
use manager_core::{Config, Manager, Paths, Request};
use serde_json::Value;

#[tokio::test]
async fn live_read_only_smoke() {
    if std::env::var("LW_LIVE_SMOKE").as_deref() != Ok("1") {
        eprintln!("live smoke test skipped (set LW_LIVE_SMOKE=1)");
        return;
    }
    let umbrella = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let env_file = std::env::var_os("LW_ENV_FILE")
        .map(PathBuf::from)
        .unwrap_or_else(|| umbrella.join(".env"));
    let fights = umbrella.join("leekwars-private/data/fights");
    let folder = std::env::var("LW_SMOKE_FOLDER").unwrap_or_else(|_| "verdant".into());
    let mut config = Config {
        read_only: true,
        env_file: Some(env_file),
        ..Config::default()
    };
    config.api.key_scope = manager_core::KeyScope::Account;
    let home = tempfile::tempdir().unwrap();
    let m = Manager::builder(Paths::under(home.path()))
        .config(config)
        .secrets(Arc::new(MemoryStore::default()))
        .build()
        .unwrap();
    assert!(m.is_read_only());
    let accounts = m.account_names();
    println!("accounts with a key: {}", accounts.len());
    assert!(!accounts.is_empty(), "no LEEKWARS_TOKEN_<NAME> found");

    // The scope table against the site's own service list.
    let services: Value = serde_json::from_slice(&site_services(&m).await).unwrap();
    let mut mismatches = Vec::new();
    for (endpoint, scope) in ENDPOINT_SCOPES {
        let live = services.as_array().and_then(|list| {
            list.iter().find(|s| {
                format!(
                    "{}/{}",
                    s["module"].as_str().unwrap_or(""),
                    s["function"].as_str().unwrap_or("")
                ) == *endpoint
            })
        });
        let live = live
            .and_then(|s| s["scope"].as_str())
            .and_then(Scope::parse);
        if live != Some(*scope) {
            mismatches.push(format!("{endpoint}: table {scope:?}, site {live:?}"));
        }
    }
    println!(
        "scope table: {} endpoints, {} mismatches {mismatches:?}",
        ENDPOINT_SCOPES.len(),
        mismatches.len()
    );

    let mut total_leeks = 0;
    for name in &accounts {
        let summary = m.account_summary(name).await.unwrap();
        total_leeks += summary.leeks.len();
        let leek_ids: Vec<u64> = summary.leeks.iter().map(|l| l.id).collect();
        let inv = m.inventory(name, false).await.unwrap();
        let lists: std::collections::BTreeMap<&str, usize> =
            inv.stacks.iter().fold(Default::default(), |mut acc, s| {
                *acc.entry(s.list.as_str()).or_default() += 1;
                acc
            });
        println!(
            "{name}: farmer {} · leeks {leek_ids:?} · stacks {lists:?} · restat potions {} (admin {}) · alteration items {}",
            summary.farmer_id, inv.restat_potions, inv.admin_restat_potions, inv.alteration_items
        );
        if let Some(first) = summary.leeks.first() {
            let d = m.leek_detail(name, &first.id.to_string()).await.unwrap();
            println!(
                "  leek {}: level {} · {} weapons · {} chips · {} components · loadout inferred: {} · unexplained stats: {}",
                d.id,
                d.level,
                d.weapons.len(),
                d.chips.len(),
                d.components.iter().flatten().count(),
                d.loadout.is_some(),
                d.residual.len()
            );
        }
        match m
            .plan(Request::AiPull {
                accounts: vec![name.clone()],
                folder: folder.clone(),
                rebase: false,
            })
            .await
        {
            Ok(plan) => {
                assert!(!plan.saved);
                println!(
                    "  dry-run ai.pull `{folder}`: {} call(s), saved: {}",
                    plan.calls.len(),
                    plan.saved
                );
            }
            Err(e) => println!(
                "  dry-run ai.pull `{folder}`: refused ({})",
                short(&e.to_string())
            ),
        }
    }
    let harvest = m
        .harvest_fights(
            &accounts,
            fights
                .exists()
                .then_some(fights.as_path())
                .or(Some(home.path())),
            0,
        )
        .await
        .unwrap();
    for a in &harvest.accounts {
        println!(
            "  fights {}: {} finished in histories, {} not in the corpus",
            a.account, a.seen, a.new
        );
    }
    println!(
        "total: {} accounts, {total_leeks} leeks, {} fights missing from the corpus (nothing fetched or written)",
        accounts.len(),
        harvest.missing
    );
    assert_eq!(harvest.added, 0);
    assert!(
        !m.paths().data_dir.exists(),
        "read-only run wrote local files"
    );
}

fn short(s: &str) -> String {
    s.chars().take(120).collect()
}

/// `service/get-all` (public).
async fn site_services(m: &Manager) -> Vec<u8> {
    let client = leekwars_api::Client::builder()
        .base_url(m.config().api.base_url.clone())
        .build()
        .unwrap();
    client
        .services(leekwars_api::CachePolicy::Bypass)
        .await
        .unwrap()
}
