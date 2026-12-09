//! Daily automation: `lw daily`, `lw garden`, `lw tournament`, `lw br`, `lw routine`.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use clap::{Args, Subcommand};
use manager_core::routine::{Distribution, ItemState, RoutineReport, RunOptions, timer_units};
use manager_core::{
    BossOptions, DailyStatus, Entrant, FightTarget, Manager, OpponentPolicy, Pacing, Request,
};

use crate::{Accounts, Out, print_submitted, targets};

/// Who fights: one of `--leek`, `--farmer`, `--composition`.
#[derive(Args)]
#[group(required = true, multiple = false)]
pub(crate) struct Fighter {
    /// Leek id or name (solo fights).
    #[arg(long)]
    leek: Option<String>,
    /// The farmer (farmer fights).
    #[arg(long)]
    farmer: bool,
    /// Team composition id (team fights).
    #[arg(long)]
    composition: Option<u64>,
}

#[derive(Subcommand)]
pub(crate) enum GardenCmd {
    /// The opponents the garden offers now (they change with every fight).
    Opponents {
        /// Account.
        #[arg(long)]
        account: String,
        #[command(flatten)]
        fighter: Fighter,
    },
    /// Plan garden fights (each opponent is chosen when its fight starts).
    Fight {
        /// Account.
        #[arg(long)]
        account: String,
        #[command(flatten)]
        fighter: Fighter,
        /// Fights.
        #[arg(long, default_value_t = 1)]
        count: u32,
        /// Opponent policy: weakest, suggested, strongest, random, predictor, batch (LW+).
        #[arg(long, default_value = "weakest")]
        policy: String,
        /// Pacing: wait (each fight is generated before the next starts) or fast.
        #[arg(long, default_value = "wait")]
        pacing: String,
        /// Keep fighting when a leek levels up (by default, with `wait` pacing, its fights
        /// stop and it is flagged for re-optimisation).
        #[arg(long)]
        through_level_ups: bool,
    },
    /// What the account could do against the bosses: the best leeks per boss and the
    /// estimated odds (reads only).
    Bosses {
        /// Account.
        #[arg(long)]
        account: String,
        /// Leeks to consider (id or name; default: all).
        #[arg(long = "leek")]
        leeks: Vec<String>,
        /// Bosses to consider (id or name; default: all).
        #[arg(long = "boss")]
        bosses: Vec<String>,
    },
    /// Plan boss fights (one garden fight each), refused below the odds asked.
    Boss {
        /// Account.
        #[arg(long)]
        account: String,
        /// Boss id or name (`nasu_samurai`, …).
        #[arg(long)]
        boss: String,
        /// Participants (id or name; at most 8).
        #[arg(long = "leek", required = true)]
        leeks: Vec<String>,
        /// Fights.
        #[arg(long, default_value_t = 1)]
        count: u32,
        /// Lowest estimated probability of winning (0 to 1).
        #[arg(long, default_value_t = 0.8)]
        min_win: f64,
        /// Pacing: wait or fast.
        #[arg(long, default_value = "wait")]
        pacing: String,
        /// Keep fighting when a participant levels up.
        #[arg(long)]
        through_level_ups: bool,
    },
    /// Plan buying the 50-fight pack with habs (an `account` key) and using it.
    BuyFights {
        /// Account.
        #[arg(long)]
        account: String,
    },
}

/// What to (un)register to the tournaments.
#[derive(Args)]
pub(crate) struct Entrants {
    /// Account.
    #[arg(long)]
    account: String,
    /// Leeks (id or name).
    #[arg(long = "leek")]
    leeks: Vec<String>,
    /// The farmer.
    #[arg(long)]
    farmer: bool,
    /// Team compositions (ids).
    #[arg(long = "composition")]
    compositions: Vec<u64>,
}

#[derive(Subcommand)]
pub(crate) enum TournamentCmd {
    /// Plan registering to the next tournaments.
    Register(Entrants),
    /// Plan unregistering from the tournaments.
    Unregister(Entrants),
}

/// Leeks for the battle royale.
#[derive(Args)]
pub(crate) struct BrLeeks {
    /// Account.
    #[arg(long)]
    account: String,
    /// Leeks (id or name; default: every leek of level 20 or more).
    #[arg(long = "leek")]
    leeks: Vec<String>,
}

#[derive(Subcommand)]
pub(crate) enum BrCmd {
    /// Plan registering leeks to the automatic battle royale (session only).
    Register(BrLeeks),
    /// Plan unregistering leeks from the automatic battle royale (session only).
    Unregister(BrLeeks),
}

#[derive(Subcommand)]
pub(crate) enum RoutineCmd {
    /// The routines of the config, their problems and last runs.
    List,
    /// Run a routine: pre-approved plans run, the others wait for `lw plan confirm`.
    Run {
        /// Routine name.
        name: String,
        /// Compute the plans only: nothing stored, nothing sent.
        #[arg(long)]
        dry_run: bool,
        /// Plan only what a pre-approval covers (what timers use).
        #[arg(long)]
        unattended: bool,
        /// Ignore what already ran today.
        #[arg(long)]
        force: bool,
    },
    /// Past runs, newest first.
    Runs {
        /// Routine (default: every routine).
        #[arg(long)]
        routine: Option<String>,
        /// Runs.
        #[arg(long, default_value_t = 5)]
        limit: u32,
    },
    /// Write a systemd user timer running the routine every day (does not enable it).
    InstallTimer {
        /// Routine name.
        name: String,
        /// Time of day, HH:MM (the machine's local time).
        #[arg(long)]
        at: String,
        /// Directory of the units (default: ~/.config/systemd/user).
        #[arg(long)]
        dir: Option<PathBuf>,
    },
}

/// The daily commands.
pub(crate) enum DailyCmd {
    Status(Accounts),
    Garden(GardenCmd),
    Tournament(TournamentCmd),
    Br(BrCmd),
    Routine(RoutineCmd),
}

async fn leek_id(m: &Manager, account: &str, leek: &str) -> Result<u64> {
    Ok(m.find_leek(account, leek).await?.id)
}

async fn target(m: &Manager, account: &str, f: &Fighter) -> Result<FightTarget> {
    Ok(match (&f.leek, f.farmer, f.composition) {
        (Some(leek), _, _) => FightTarget::Solo {
            leek: leek_id(m, account, leek).await?,
        },
        (_, true, _) => FightTarget::Farmer,
        (_, _, Some(composition)) => FightTarget::Team { composition },
        _ => bail!("give --leek, --farmer or --composition"),
    })
}

fn yes_no(v: Option<bool>) -> &'static str {
    match v {
        Some(true) => "yes",
        Some(false) => "no",
        None => "?",
    }
}

fn print_status(s: &DailyStatus) {
    println!(
        "{:<12} fights {}/{} · team fights {}/{} · battle royale {}/{}{}",
        s.account,
        s.fights,
        s.max_fights,
        s.team_fights,
        s.max_team_fights,
        s.br_fights,
        s.max_br_fights,
        if s.lwplus { " · LW+" } else { "" }
    );
    println!(
        "             farmer tournament: {}{}",
        yes_no(s.farmer_tournament),
        if s.tournaments_enabled {
            ""
        } else {
            " (tournaments not open)"
        }
    );
    for l in &s.leeks {
        println!(
            "             leek {:<16} L{:<3} tournament: {:<3} battle royale: {}",
            l.name,
            l.level,
            yes_no(l.tournament),
            yes_no(l.auto_br)
        );
    }
    for c in &s.compositions {
        println!(
            "             team {:<16} fights {} · tournament: {}",
            c.name,
            c.fights,
            yes_no(Some(c.tournament))
        );
    }
    for f in &s.reopt {
        println!(
            "             re-optimise {:<16} {} (lw loadout optimize --account {} --leek {})",
            f.leek_name, f.reason, s.account, f.leek
        );
        if let Some(note) = &f.note {
            println!("                         {note}");
        }
    }
    if !s.loot_today.is_empty() {
        println!("             loot today: {}", loot_text(&s.loot_today));
    }
    if !s.drops_today.is_empty() {
        println!(
            "             of which fight drops: {}",
            loot_text(&s.drops_today)
        );
    }
}

fn loot_text(lines: &[manager_core::LootLine]) -> String {
    lines
        .iter()
        .map(|l| format!("{} {:+}", l.name, l.quantity))
        .collect::<Vec<_>>()
        .join(" · ")
}

fn mark(state: ItemState) -> &'static str {
    match state {
        ItemState::Executed => "ran",
        ItemState::Failed => "FAILED",
        ItemState::Pending => "to confirm",
        ItemState::WouldRun => "would run",
        ItemState::NeedsApproval => "needs approval",
        ItemState::Nothing => "nothing to do",
        ItemState::Done => "done today",
        ItemState::Refused => "refused",
        ItemState::Error => "ERROR",
        ItemState::Harvested => "harvested",
    }
}

fn shares_text(d: &Distribution) -> String {
    if d.shares.is_empty() {
        return "nothing to share".to_owned();
    }
    d.shares
        .iter()
        .map(|s| match s.level {
            Some(l) => format!("{} {} (L{l}) {}", s.kind, s.name, s.fights),
            None => format!("{} {} {}", s.kind, s.name, s.fights),
        })
        .collect::<Vec<_>>()
        .join(" · ")
}

fn print_report(r: &RoutineReport) {
    let mode = match (r.dry_run, r.unattended) {
        (true, _) => " (dry run: nothing stored or sent)",
        (false, true) => " (unattended: pre-approved plans only)",
        _ => "",
    };
    println!("routine {} · {}{mode}", r.routine, r.day);
    for s in &r.steps {
        println!("{}. {}", s.index + 1, s.label);
        if let Some(e) = &s.error {
            println!("   ERROR: {e}");
        }
        for d in &s.distributions {
            println!(
                "   {} · {} · {} fights left{}{}: {}{}",
                d.account,
                d.behavior,
                d.fights_left,
                if d.keep > 0 {
                    format!(", {} kept", d.keep)
                } else {
                    String::new()
                },
                if d.reserved > 0 {
                    format!(", {} reserved", d.reserved)
                } else {
                    String::new()
                },
                shares_text(d),
                d.note
                    .as_ref()
                    .map(|n| format!(" ({n})"))
                    .unwrap_or_default()
            );
        }
        for i in &s.items {
            let mut line = format!("   [{}] {}", mark(i.state), i.title);
            if let Some(a) = &i.account {
                line.push_str(&format!(" · {a}"));
            }
            if let Some(p) = &i.plan_id {
                line.push_str(&format!(" · plan {p}"));
            }
            if let Some(p) = &i.preapproval {
                line.push_str(&format!(" · pre-approved by `{p}`"));
            }
            if let Some(m) = &i.message {
                line.push_str(&format!(" · {m}"));
            }
            println!("{line}");
        }
    }
    for u in &r.level_ups {
        println!(
            "level-up: {} · {} {} → {} (flagged for re-optimisation)",
            u.account, u.name, u.from, u.to
        );
    }
    let mut accounts: Vec<&str> = r.loot.iter().map(|l| l.account.as_str()).collect();
    accounts.dedup();
    for a in accounts {
        let lines: Vec<manager_core::LootLine> =
            r.loot.iter().filter(|l| l.account == a).cloned().collect();
        println!("loot: {a} · {}", loot_text(&lines));
    }
    for u in &r.unlocks {
        println!(
            "unlocked: {} · {}: {} (flagged for re-optimisation)",
            u.account, u.leek_name, u.reason
        );
    }
    let t = r.totals;
    println!(
        "summary: {} ran, {} failed, {} to confirm, {} would run, {} need approval, {} nothing to do, {} done today, {} refused, {} errors · {} garden fights · {} fights harvested",
        t.executed,
        t.failed,
        t.pending,
        t.would_run,
        t.needs_approval,
        t.nothing,
        t.done,
        t.refused,
        t.errors,
        t.fights,
        t.harvested
    );
    if t.pending > 0 {
        println!("pending plans expire in 15 minutes: lw plan list, then lw plan confirm <id>");
    }
}

fn print_boss_options(o: &BossOptions) {
    println!(
        "{} · {} garden fights left (a boss fight costs one) · {} recorded boss fight{} as evidence",
        o.account,
        o.fights_left,
        o.records,
        if o.records == 1 { "" } else { "s" }
    );
    for c in &o.choices {
        println!(
            "  {:<16} L{:<3} {:>3.0} % with {} ({}: {})",
            c.boss.name,
            c.boss.level,
            c.estimate.probability * 100.0,
            c.participants
                .iter()
                .map(|l| format!("{} (L{})", l.name, l.level))
                .collect::<Vec<_>>()
                .join(", "),
            c.estimate.method,
            c.estimate.evidence
        );
    }
}

fn units_dir(dir: Option<PathBuf>) -> Result<PathBuf> {
    if let Some(d) = dir {
        return Ok(d);
    }
    let config = std::env::var_os("XDG_CONFIG_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
        .context("no home directory: pass --dir")?;
    Ok(config.join("systemd/user"))
}

/// Runs a daily command.
pub(crate) async fn run(m: &Manager, out: &Out, cmd: DailyCmd, home: Option<&Path>) -> Result<()> {
    match cmd {
        DailyCmd::Status(accounts) => {
            let mut all = Vec::new();
            for name in targets(m, &accounts) {
                all.push(m.daily_status(&name).await?);
            }
            out.print(&all, |all| all.iter().for_each(print_status))?;
        }
        DailyCmd::Garden(GardenCmd::Opponents { account, fighter }) => {
            let t = target(m, &account, &fighter).await?;
            let list = m.garden_opponents(&account, &t).await?;
            out.print(&list, |list| {
                for o in list {
                    println!(
                        "{:<10} {:<20} level {:<5} talent {:<6}{}",
                        o.id,
                        o.name,
                        o.level.map_or("-".to_owned(), |l| l.to_string()),
                        o.talent,
                        o.power.map(|p| format!(" power {p}")).unwrap_or_default()
                    );
                }
            })?;
        }
        DailyCmd::Garden(GardenCmd::Fight {
            account,
            fighter,
            count,
            policy,
            pacing,
            through_level_ups,
        }) => {
            let policy: OpponentPolicy = policy.parse().map_err(anyhow::Error::msg)?;
            let pacing: Pacing = pacing.parse().map_err(anyhow::Error::msg)?;
            let target = target(m, &account, &fighter).await?;
            let s = m
                .submit(Request::GardenFight {
                    account,
                    target,
                    count,
                    policy,
                    pacing,
                    stop_on_level_up: !through_level_ups,
                })
                .await?;
            print_submitted(out, &s)?;
        }
        DailyCmd::Garden(GardenCmd::Bosses {
            account,
            leeks,
            bosses,
        }) => {
            let o = m.boss_options(&account, &leeks, &bosses).await?;
            out.print(&o, print_boss_options)?;
        }
        DailyCmd::Garden(GardenCmd::Boss {
            account,
            boss,
            leeks,
            count,
            min_win,
            pacing,
            through_level_ups,
        }) => {
            if !(0.0..=1.0).contains(&min_win) {
                bail!("--min-win is a probability, between 0 and 1");
            }
            let pacing: Pacing = pacing.parse().map_err(anyhow::Error::msg)?;
            let b = m
                .bosses()
                .await?
                .into_iter()
                .find(|b| b.named(&boss))
                .with_context(|| format!("no boss `{boss}`"))?;
            let mut participants = Vec::new();
            for leek in &leeks {
                participants.push(leek_id(m, &account, leek).await?);
            }
            let s = m
                .submit(Request::GardenBoss {
                    account,
                    boss: b.id,
                    participants,
                    count,
                    min_win: (min_win * 1000.0).round() as u32,
                    pacing,
                    stop_on_level_up: !through_level_ups,
                })
                .await?;
            print_submitted(out, &s)?;
        }
        DailyCmd::Garden(GardenCmd::BuyFights { account }) => {
            print_submitted(out, &m.submit(Request::GardenBuyFights { account }).await?)?;
        }
        DailyCmd::Tournament(cmd) => {
            let (register, e) = match cmd {
                TournamentCmd::Register(e) => (true, e),
                TournamentCmd::Unregister(e) => (false, e),
            };
            let mut entrants = Vec::new();
            for leek in &e.leeks {
                entrants.push(Entrant::Leek {
                    leek: leek_id(m, &e.account, leek).await?,
                });
            }
            if e.farmer {
                entrants.push(Entrant::Farmer);
            }
            entrants.extend(
                e.compositions
                    .iter()
                    .map(|&composition| Entrant::Team { composition }),
            );
            if entrants.is_empty() {
                bail!("give --leek, --farmer or --composition");
            }
            let request = if register {
                Request::TournamentRegister {
                    account: e.account,
                    entrants,
                }
            } else {
                Request::TournamentUnregister {
                    account: e.account,
                    entrants,
                }
            };
            print_submitted(out, &m.submit(request).await?)?;
        }
        DailyCmd::Br(cmd) => {
            let (register, b) = match cmd {
                BrCmd::Register(b) => (true, b),
                BrCmd::Unregister(b) => (false, b),
            };
            let mut leeks = Vec::new();
            if b.leeks.is_empty() {
                let status = m.daily_status(&b.account).await?;
                leeks.extend(
                    status
                        .leeks
                        .iter()
                        .filter(|l| !register || l.level >= 20)
                        .map(|l| l.id),
                );
            }
            for leek in &b.leeks {
                leeks.push(leek_id(m, &b.account, leek).await?);
            }
            let request = if register {
                Request::BrRegister {
                    account: b.account,
                    leeks,
                }
            } else {
                Request::BrUnregister {
                    account: b.account,
                    leeks,
                }
            };
            print_submitted(out, &m.submit(request).await?)?;
        }
        DailyCmd::Routine(RoutineCmd::List) => {
            let list = m.routines()?;
            out.print(&list, |list| {
                if list.is_empty() {
                    println!("no routine: add [[routine]] tables to the config");
                }
                for r in list {
                    println!(
                        "{}{}",
                        r.name,
                        r.description
                            .as_ref()
                            .map(|d| format!(" · {d}"))
                            .unwrap_or_default()
                    );
                    for s in &r.steps {
                        println!("  {}. {} · {}", s.index + 1, s.label, s.summary);
                    }
                    for p in &r.problems {
                        println!("  problem: {p}");
                    }
                    match r.runs.first() {
                        Some(run) => println!(
                            "  last run {} · {} ran, {} to confirm, {} failed, {} errors, {} fights",
                            run.day,
                            run.totals.executed,
                            run.totals.pending,
                            run.totals.failed,
                            run.totals.errors,
                            run.totals.fights
                        ),
                        None => println!("  never run"),
                    }
                }
            })?;
        }
        DailyCmd::Routine(RoutineCmd::Run {
            name,
            dry_run,
            unattended,
            force,
        }) => {
            let report = m
                .run_routine(
                    &name,
                    RunOptions {
                        dry_run,
                        unattended,
                        force,
                    },
                )
                .await?;
            out.print(&report, print_report)?;
            if !report.ok() {
                bail!("routine `{name}` had failures");
            }
        }
        DailyCmd::Routine(RoutineCmd::Runs { routine, limit }) => {
            let runs = m.routine_runs(routine.as_deref(), limit)?;
            out.print(&runs, |runs| {
                if runs.is_empty() {
                    println!("no run recorded");
                }
                for r in runs {
                    print_report(r);
                    println!();
                }
            })?;
        }
        DailyCmd::Routine(RoutineCmd::InstallTimer { name, at, dir }) => {
            if m.config().routine(&name).is_none() {
                bail!("no routine `{name}` in the config");
            }
            let exe = std::env::current_exe().context("the lw binary's path")?;
            let home = home.map(std::path::absolute).transpose()?;
            let units = timer_units(&name, &at, &exe, home.as_deref())?;
            let dir = units_dir(dir)?;
            std::fs::create_dir_all(&dir).with_context(|| dir.display().to_string())?;
            for (file, text) in [
                (&units.service_name, &units.service),
                (&units.timer_name, &units.timer),
            ] {
                let path = dir.join(file);
                std::fs::write(&path, text).with_context(|| path.display().to_string())?;
                println!("wrote {}", path.display());
            }
            println!("the timer is not enabled; to enable it:");
            println!(
                "  systemctl --user daemon-reload && systemctl --user enable --now {}",
                units.timer_name
            );
            println!(
                "check it with: systemctl --user list-timers; journalctl --user -u {}",
                units.service_name
            );
            println!(
                "runs are unattended: only plans a [[preapproved]] entry covers are made (see `lw routine run {name} --dry-run`)"
            );
        }
    }
    Ok(())
}
