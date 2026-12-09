//! Read-only smoke test of the daily automation against leekwars.com, across every account
//! with a key: fights left, registration states, the garden's opponents, and a dry run of a
//! routine covering every step (nothing is stored or sent: the manager is read-only).
//!
//! Runs only with `LW_LIVE_SMOKE=1` (never in CI). Tokens come from `LW_ENV_FILE` (default:
//! the umbrella's `.env`). Prints counts and states only, never a token.
//!
//! ```sh
//! LW_LIVE_SMOKE=1 cargo test -p manager-core --test live_daily -- --nocapture
//! ```

use std::path::PathBuf;
use std::sync::Arc;

use manager_core::routine::{ItemState, RunOptions};
use manager_core::secrets::MemoryStore;
use manager_core::{Config, FightTarget, Manager, Paths};

const ROUTINE: &str = r#"
[[preapproved]]
name = "garden"
action = "garden.fight"
accounts = ["*"]
max_fights = 200

[[preapproved]]
name = "tournaments"
action = "tournament.register"
accounts = ["*"]

[[routine]]
name = "smoke"
steps = [
    { action = "garden.fight", fights = "all", policy = "weakest" },
    { action = "garden.fight", behavior = "balanced", team = true, team_keep = 0 },
    { action = "garden.fight", behavior = "equalize", keep = 10 },
    { action = "garden.buy_fights" },
    { action = "leek.capital", stat = "life" },
    { action = "tournament.register" },
    { action = "br.register" },
    { action = "fights.harvest" },
]
"#;

#[tokio::test]
async fn live_daily_read_only_smoke() {
    if std::env::var("LW_LIVE_SMOKE").as_deref() != Ok("1") {
        eprintln!("live smoke test skipped (set LW_LIVE_SMOKE=1)");
        return;
    }
    let umbrella = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let env_file = std::env::var_os("LW_ENV_FILE")
        .map(PathBuf::from)
        .unwrap_or_else(|| umbrella.join(".env"));
    let mut config = Config::parse(ROUTINE).unwrap();
    config.read_only = true;
    config.env_file = Some(env_file);
    config.api.key_scope = manager_core::KeyScope::Account;
    let fights = umbrella.join("leekwars-private/data/fights");
    config.workspace.fights_dir = fights.exists().then_some(fights);
    let home = tempfile::tempdir().unwrap();
    let m = Manager::builder(Paths::under(home.path()))
        .config(config)
        .secrets(Arc::new(MemoryStore::default()))
        .build()
        .unwrap();
    assert!(m.is_read_only());
    let accounts = m.account_names();
    assert!(!accounts.is_empty(), "no LEEKWARS_TOKEN_<NAME> found");
    println!(
        "day {} · {} accounts",
        m.routine_day().unwrap(),
        accounts.len()
    );
    for name in &accounts {
        let d = m.daily_status(name).await.unwrap();
        let yes = |v: Option<bool>| match v {
            Some(true) => "y",
            Some(false) => "n",
            None => "?",
        };
        println!(
            "{name}: fights {}/{} · team {}/{} · br {}/{} · lw+ {} · tournaments open {} · farmer tournament {}",
            d.fights,
            d.max_fights,
            d.team_fights,
            d.max_team_fights,
            d.br_fights,
            d.max_br_fights,
            d.lwplus,
            d.tournaments_enabled,
            yes(d.farmer_tournament)
        );
        for l in &d.leeks {
            println!(
                "  leek {} L{}: tournament {} · auto br {}",
                l.id,
                l.level,
                yes(l.tournament),
                yes(l.auto_br)
            );
        }
        for c in &d.compositions {
            println!(
                "  composition {}: {} team fights · tournament {}",
                c.id,
                c.fights,
                if c.tournament { "y" } else { "n" }
            );
        }
        if let Some(l) = d.leeks.first() {
            let o = m
                .garden_opponents(name, &FightTarget::Solo { leek: l.id })
                .await
                .unwrap();
            println!("  {} opponents offered to leek {}", o.len(), l.id);
        }
    }
    let report = m.run_routine("smoke", RunOptions::default()).await.unwrap();
    assert!(report.dry_run);
    for s in &report.steps {
        if let Some(e) = &s.error {
            println!("step {}: error {e}", s.label);
        }
        for d in &s.distributions {
            println!(
                "  {} · {} · {} left, {} kept → {}{}",
                s.label,
                d.behavior,
                d.fights_left,
                d.keep,
                d.shares
                    .iter()
                    .map(|x| format!("{} {}", x.kind, x.fights))
                    .collect::<Vec<_>>()
                    .join(", "),
                d.note
                    .as_deref()
                    .map(|n| format!(" ({n})"))
                    .unwrap_or_default()
            );
        }
        for i in &s.items {
            println!(
                "  {} · {} · {:?} · {} fights · {}",
                s.label,
                i.account.as_deref().unwrap_or("-"),
                i.state,
                i.fights,
                i.message.as_deref().unwrap_or("")
            );
            assert!(
                !matches!(i.state, ItemState::Executed | ItemState::Pending),
                "a read-only run must not plan for real"
            );
        }
    }
    println!("totals: {:?}", report.totals);
    assert!(
        m.plans(true).unwrap().is_empty(),
        "a read-only run stored plans"
    );
    assert!(
        !m.paths().data_dir.exists(),
        "read-only run wrote local files"
    );
}
