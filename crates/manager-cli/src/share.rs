//! `lw fight`: reproduce a fight on leekwars.com as an official test fight, see what a
//! reproduction gave, compare two fights.

use std::time::Duration;

use anyhow::{Result, anyhow};
use clap::Subcommand;
use manager_core::{
    FightComparison, FightSource, IssueLevel, Manager, ReproduceOptions, Reproduction,
    ReproductionResult, Request,
};

use crate::{Out, print_submitted};

#[derive(Subcommand)]
pub(crate) enum FightCmd {
    /// Plan reproducing a fight as an official test fight (test leeks, a test scenario with
    /// the fight's seed, maybe a test map; then the run). Confirm the plan, then
    /// `lw fight result <plan>`.
    Reproduce {
        /// Fight id (or its URL), or a fight record file (`fight/get` format).
        fight: String,
        /// Account the test fight runs on.
        #[arg(long)]
        account: String,
        /// AI file (on the account) every leek plays with.
        #[arg(long)]
        ai: Option<String>,
        /// AI file for the leeks whose AI is unknown or not on the account (opponents).
        #[arg(long)]
        fallback_ai: Option<String>,
        /// Give the map explicitly (obstacles, starting cells) instead of regenerating it from
        /// the seed: exact cells, but later random events differ.
        #[arg(long)]
        explicit_map: bool,
        /// Only show the reproduction (scenario, what is not expressible, the calls): no plan.
        #[arg(long)]
        dry_run: bool,
    },
    /// The official fight a confirmed reproduction plan ran, and its comparison with the
    /// source.
    Result {
        /// Plan id.
        plan: String,
        /// Seconds to wait for the site to finish the fight.
        #[arg(long, default_value_t = 60)]
        wait: u64,
    },
    /// Compare two fights (ids or record files): winner, map, leeks, first differing action.
    Compare {
        /// First fight.
        a: String,
        /// Second fight.
        b: String,
    },
}

fn source(text: &str) -> Result<FightSource> {
    FightSource::parse(text).map_err(|e| anyhow!(e))
}

fn print_reproduction(r: &Reproduction) {
    let s = &r.source;
    let what = if s.id > 0 {
        format!("fight {}", s.id)
    } else {
        "record".to_owned()
    };
    println!(
        "{what} · {} · {} · seed {} · winner {} · {} turns · {} actions",
        s.fight_type_name,
        s.context_name,
        s.seed,
        s.winner,
        s.duration.map_or_else(|| "?".to_owned(), |d| d.to_string()),
        s.actions
    );
    println!(
        "on `{}`: {} test scenario, seed {}, map {} ({} obstacles)",
        r.account,
        s.fight_type_name,
        r.seed.map_or_else(|| "-".to_owned(), |x| x.to_string()),
        r.map.mode,
        r.map.obstacles
    );
    println!("test leeks:");
    for l in &r.leeks {
        let d = &l.data;
        let stat = |k: &str| d[k].as_i64().unwrap_or(0);
        println!(
            "  {} (entity {}, team {} → {}) level {} · life {} str {} wis {} agi {} res {} sci {} mag {} freq {} tp {} mp {} cores {} ram {} · {} weapons, {} chips",
            l.name,
            l.entity,
            l.team,
            l.scenario_team + 1,
            l.level,
            stat("life"),
            stat("strength"),
            stat("wisdom"),
            stat("agility"),
            stat("resistance"),
            stat("science"),
            stat("magic"),
            stat("frequency"),
            stat("tp"),
            stat("mp"),
            stat("cores"),
            stat("ram"),
            d["weapons"].as_array().map_or(0, Vec::len),
            d["chips"].as_array().map_or(0, Vec::len),
        );
        println!(
            "     AI {} ({}){}",
            l.ai.as_deref().unwrap_or("-"),
            l.ai_origin,
            l.owner
                .as_deref()
                .map(|o| format!(" · leek of account {o}"))
                .unwrap_or_default()
        );
    }
    let blocking: Vec<_> = r
        .issues
        .iter()
        .filter(|i| i.level == IssueLevel::Blocking)
        .collect();
    if !blocking.is_empty() {
        println!("not shareable:");
        for i in blocking {
            println!("  - {}: {}", i.subject, i.message);
        }
    }
    println!("approximations:");
    for i in r
        .issues
        .iter()
        .filter(|i| i.level == IssueLevel::Approximation)
    {
        println!("  - {}: {}", i.subject, i.message);
    }
    if !r.calls.is_empty() {
        println!("calls ({}):", r.calls.len());
        for (i, c) in r.calls.iter().enumerate() {
            println!("  {}. {c}", i + 1);
            println!("     {}", c.note);
        }
    }
    for m in &r.missing_credentials {
        println!("missing credential: {m}");
    }
}

fn print_comparison(c: &FightComparison) {
    println!("{}", c.verdict);
    println!(
        "  first:  fight {} · seed {} · winner {} · {} actions",
        c.a.id, c.a.seed, c.a.winner, c.a.actions
    );
    println!(
        "  second: fight {} · seed {} · winner {} · {} actions",
        c.b.id, c.b.seed, c.b.winner, c.b.actions
    );
    for d in c.map_differences.iter().chain(&c.leek_differences) {
        println!("  - {d}");
    }
    if let Some(d) = &c.divergence {
        let show = |v: &Option<serde_json::Value>| {
            v.as_ref()
                .map_or_else(|| "(end of log)".to_owned(), |v| v.to_string())
        };
        println!(
            "  first difference: action {} (turn {}): {} vs {}",
            d.index,
            d.turn,
            show(&d.a),
            show(&d.b)
        );
    }
}

fn print_result(r: &ReproductionResult) {
    println!("official fight: {}", r.url);
    match &r.comparison {
        Some(c) => print_comparison(c),
        None => println!(
            "not finished yet: run `lw fight result {}` again",
            r.plan_id
        ),
    }
}

pub(crate) async fn run(m: &Manager, out: &Out, cmd: FightCmd) -> Result<()> {
    match cmd {
        FightCmd::Reproduce {
            fight,
            account,
            ai,
            fallback_ai,
            explicit_map,
            dry_run,
        } => {
            let source = source(&fight)?;
            if dry_run {
                let options = ReproduceOptions {
                    ai,
                    fallback_ai,
                    explicit_map,
                };
                let r = m.reproduction(&account, &source, &options).await?;
                return out.print(&r, print_reproduction);
            }
            let s = m
                .submit(Request::FightReproduce {
                    account,
                    source,
                    ai,
                    fallback_ai,
                    explicit_map,
                })
                .await?;
            print_submitted(out, &s)?;
            if !out.json && s.plan.saved {
                println!(
                    "once confirmed: lw fight result {} (official link and comparison)",
                    s.plan.id
                );
            }
            Ok(())
        }
        FightCmd::Result { plan, wait } => {
            let r = m
                .reproduction_result(&plan, Duration::from_secs(wait))
                .await?;
            out.print(&r, print_result)
        }
        FightCmd::Compare { a, b } => {
            let c = m.compare_fights(&source(&a)?, &source(&b)?).await?;
            out.print(&c, print_comparison)
        }
    }
}
