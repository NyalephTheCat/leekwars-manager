//! `lw`: command line of the Leek Wars account manager (unofficial).
//!
//! A thin front-end: every command calls `manager_core::Manager` and prints what it returns,
//! as text or (with `--json`) as JSON. Account writes print a plan; `lw plan confirm <id>`
//! executes it.

mod daily;
mod share;

use std::collections::BTreeMap;
use std::net::{Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;

use anyhow::{Context, Result, bail};
use clap::{Args, Parser, Subcommand};
use manager_core::{
    Currency, Error as CoreError, Manager, Outcome, Paths, Plan, Request, Submitted, Zeroizing,
};
use serde::Serialize;

#[derive(Parser)]
#[command(name = "lw", version, about = "Leek Wars account manager (unofficial)")]
struct Cli {
    /// Disable every write, local or remote: plans become dry runs.
    #[arg(long, global = true)]
    read_only: bool,
    /// Print JSON instead of text.
    #[arg(long, global = true)]
    json: bool,
    /// Directory holding config.toml and data/ (default: the user's config and data dirs).
    #[arg(long, global = true, env = "LW_MANAGER_HOME")]
    home: Option<PathBuf>,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// List the accounts (with --refresh: farmer, habs, crystals, leeks).
    Accounts {
        /// Fetch each account's summary.
        #[arg(long)]
        refresh: bool,
    },
    /// List the leeks of the accounts.
    Leeks(Accounts),
    /// Show or apply loadouts.
    #[command(subcommand)]
    Loadout(LoadoutCmd),
    /// AI sync through the site's git client.
    #[command(subcommand)]
    Ai(AiCmd),
    /// An account's inventory (potions and alteration items included).
    Inventory {
        /// Account.
        #[arg(long)]
        account: String,
        /// Also count the copies the leeks wear.
        #[arg(long)]
        equipped: bool,
        /// Print the inventory in lab-loadout's JSON format.
        #[arg(long)]
        lab: bool,
    },
    /// Market: list, buy.
    #[command(subcommand)]
    Market(MarketCmd),
    /// Forge: alter a component (the plan carries the server's preview).
    #[command(subcommand)]
    Forge(ForgeCmd),
    /// Session-only git operations (clone, checkout, status).
    #[command(subcommand)]
    Git(GitCmd),
    /// Fight records.
    #[command(subcommand)]
    Fights(FightsCmd),
    /// Fights left today and tournament / battle royale registrations, per account.
    Daily(Accounts),
    /// Garden: the opponents offered, garden fights (plans).
    #[command(subcommand)]
    Garden(daily::GardenCmd),
    /// Tournament registrations (plans).
    #[command(subcommand)]
    Tournament(daily::TournamentCmd),
    /// Automatic battle royale registrations (plans; session only).
    #[command(subcommand)]
    Br(daily::BrCmd),
    /// Routines from the config: list, run (through plans and pre-approvals), timers.
    #[command(subcommand)]
    Routine(daily::RoutineCmd),
    /// Reproduce a fight on leekwars.com as an official test fight; compare fights.
    #[command(subcommand)]
    Fight(share::FightCmd),
    /// Plans of account writes.
    #[command(subcommand)]
    Plan(PlanCmd),
    /// The local log of plans and executions.
    History {
        /// Entries.
        #[arg(long, default_value_t = 30)]
        limit: u32,
    },
    /// Logged-in sessions for session-only actions.
    #[command(subcommand)]
    Session(SessionCmd),
    /// Serve the local web app on 127.0.0.1 and open it in the browser.
    Serve {
        /// Port (on 127.0.0.1 only).
        #[arg(long, default_value_t = manager_server::DEFAULT_PORT)]
        port: u16,
        /// Do not open a browser; only print the launch URL.
        #[arg(long)]
        no_open: bool,
        /// Directory of the built frontend (default: this checkout's `crates/manager-web/dist`).
        #[arg(long, env = "LW_WEB_DIR")]
        web_dir: Option<PathBuf>,
    },
}

#[derive(Args)]
struct Accounts {
    /// Accounts (default: every account with an API key).
    #[arg(long = "account")]
    accounts: Vec<String>,
}

#[derive(Subcommand)]
enum LoadoutCmd {
    /// A leek's characteristics, capital and equipment.
    Show {
        /// Leek id or name.
        #[arg(long)]
        leek: String,
        /// Account.
        #[arg(long)]
        account: String,
    },
    /// Plan applying a build file (official loadout JSON, or lab-loadout TOML/JSON).
    Apply {
        /// Build file.
        build: PathBuf,
        /// Leek id or name.
        #[arg(long)]
        leek: String,
        /// Account.
        #[arg(long)]
        account: String,
    },
    /// Plan a restat (restat potion, admin potion first): all capital back.
    Restat {
        /// Leek id or name.
        #[arg(long)]
        leek: String,
        /// Account.
        #[arg(long)]
        account: String,
    },
    /// Re-optimise a leek with the lab's planner (fights in the types it plays, against
    /// opponents near its level) and plan what it finds: a build, or the unspent capital.
    Optimize {
        /// Leek id or name.
        #[arg(long)]
        leek: String,
        /// Account.
        #[arg(long)]
        account: String,
        /// Highest tier of changes: spend (new capital and owned items, the default),
        /// purchases, restat, forge (default: `[optimize] allow_*`).
        #[arg(long)]
        tier: Option<manager_core::OptimizeTier>,
        /// Show the plan without storing it (it cannot be confirmed).
        #[arg(long)]
        dry_run: bool,
    },
    /// Plan spending a leek's unspent capital on one characteristic.
    Capital {
        /// Leek id or name.
        #[arg(long)]
        leek: String,
        /// Account.
        #[arg(long)]
        account: String,
        /// Characteristic: life, strength, wisdom, agility, resistance, science, magic,
        /// frequency, cores, ram, tp, mp.
        #[arg(long)]
        stat: String,
    },
}

#[derive(Subcommand)]
enum AiCmd {
    /// Plan `git/pull` of the AI folder on the accounts.
    Pull {
        #[command(flatten)]
        accounts: Accounts,
        /// Folder on the accounts (default: `workspace.ai_folder` in the config).
        #[arg(long)]
        folder: Option<String>,
        /// Rebase instead of merge.
        #[arg(long)]
        rebase: bool,
    },
    /// Compare the accounts' AI folder with the local working tree.
    Status {
        #[command(flatten)]
        accounts: Accounts,
        /// Folder on the accounts (default: `workspace.ai_folder` in the config).
        #[arg(long)]
        folder: Option<String>,
        /// Local tree (default: `workspace.ai_dir` in the config).
        #[arg(long)]
        dir: Option<PathBuf>,
    },
    /// Plan giving a leek an AI.
    Assign {
        /// AI file path on the account (`verdant/verdant.ls`).
        ai_path: String,
        /// Leek id or name.
        #[arg(long)]
        leek: String,
        /// Account.
        #[arg(long)]
        account: String,
    },
}

#[derive(Subcommand)]
enum MarketCmd {
    /// The catalogue with prices.
    List {
        /// Account.
        #[arg(long)]
        account: String,
        /// Part of the item name.
        #[arg(long)]
        search: Option<String>,
    },
    /// Plan a purchase.
    Buy {
        /// Item id or name.
        item: String,
        /// Account.
        #[arg(long)]
        account: String,
        /// Copies.
        #[arg(long, default_value_t = 1)]
        quantity: u32,
        /// Pay in crystals (session only) instead of habs.
        #[arg(long)]
        crystals: bool,
    },
}

#[derive(Subcommand)]
enum ForgeCmd {
    /// Plan an alteration (`--alteration <id>=<count>`, ids of the game data's alterations).
    Alter {
        /// Inventory id of the component instance.
        #[arg(long)]
        component: u64,
        /// Alteration id and count, repeatable.
        #[arg(long = "alteration", value_parser = parse_alteration)]
        alterations: Vec<(u16, u32)>,
        /// Account.
        #[arg(long)]
        account: String,
    },
}

fn parse_alteration(s: &str) -> Result<(u16, u32), String> {
    let (id, n) = s.split_once('=').unwrap_or((s, "1"));
    Ok((
        id.parse()
            .map_err(|_| format!("bad alteration id `{id}`"))?,
        n.parse().map_err(|_| format!("bad count `{n}`"))?,
    ))
}

#[derive(Subcommand)]
enum GitCmd {
    /// Plan cloning a public https repository into a new AI folder.
    Clone {
        /// Repository URL.
        url: String,
        /// New folder.
        folder: String,
        /// Account.
        #[arg(long)]
        account: String,
    },
    /// Plan checking out a branch.
    Checkout {
        /// Folder.
        folder: String,
        /// Branch.
        branch: String,
        /// Account.
        #[arg(long)]
        account: String,
    },
    /// `git status` of a folder.
    Status {
        /// Folder.
        folder: String,
        /// Account.
        #[arg(long)]
        account: String,
    },
}

#[derive(Subcommand)]
enum FightsCmd {
    /// Add the accounts' finished fights missing from the corpus.
    Harvest {
        #[command(flatten)]
        accounts: Accounts,
        /// Corpus directory (default: `workspace.fights_dir` in the config).
        #[arg(long)]
        dir: Option<PathBuf>,
        /// Fights fetched at most (default: every missing one; the rest stays queued for
        /// the next run).
        #[arg(long)]
        limit: Option<usize>,
    },
}

#[derive(Subcommand)]
enum PlanCmd {
    /// Pending plans (all with --all).
    List {
        /// Include executed, failed, stale, expired and discarded plans.
        #[arg(long)]
        all: bool,
    },
    /// A plan in full.
    Show {
        /// Plan id.
        id: String,
    },
    /// Execute a pending plan (recomputed and hash-checked first).
    Confirm {
        /// Plan id.
        id: String,
    },
    /// Discard a pending plan.
    Discard {
        /// Plan id.
        id: String,
    },
}

#[derive(Subcommand)]
enum SessionCmd {
    /// Log in (asks the password; it is not stored, the session token goes to the keyring).
    Login {
        /// Account.
        #[arg(long)]
        account: String,
        /// Login name (default: the account's `login` in the config).
        #[arg(long)]
        login: Option<String>,
    },
    /// Whether the account has a session the site accepts.
    Status {
        /// Account.
        #[arg(long)]
        account: String,
    },
    /// End the session and forget its token.
    Logout {
        /// Account.
        #[arg(long)]
        account: String,
    },
}

struct Out {
    json: bool,
}

impl Out {
    fn print<T: Serialize>(&self, value: &T, text: impl FnOnce(&T)) -> Result<()> {
        if self.json {
            println!("{}", serde_json::to_string_pretty(value)?);
        } else {
            text(value);
        }
        Ok(())
    }
}

fn print_plan(plan: &Plan) {
    let state = if plan.saved {
        plan.state.to_string()
    } else {
        "dry run".to_owned()
    };
    println!("plan {} · {} · {}", plan.id, plan.action, state);
    if !plan.title.is_empty() {
        println!("  {}", plan.title);
    }
    if plan.calls.is_empty() {
        println!("  nothing to send");
    }
    for (i, call) in plan.calls.iter().enumerate() {
        println!("  {}. {call}", i + 1);
        println!("     {}", call.note);
    }
    if !plan.changes.is_empty() {
        println!("changes:");
        for c in &plan.changes {
            println!("  {}: {} → {}", c.subject, c.before, c.after);
        }
    }
    for w in &plan.warnings {
        println!("warning: {w}");
    }
    for r in plan.risks.iter().filter(|r| r.kind != "nothing") {
        println!("risk ({:?}): {}", r.level, r.message);
    }
    let cost = plan.cost;
    if cost.habs > 0 || cost.crystals > 0 || cost.potions > 0 {
        println!(
            "cost: {} habs, {} crystals, {} restat potions",
            cost.habs, cost.crystals, cost.potions
        );
    }
    println!("input hash: {}", &plan.input_hash[..16]);
}

fn print_outcome(outcome: &Outcome) {
    match &outcome.preapproval {
        Some(p) => println!(
            "plan {} {} (pre-approved: {p})",
            outcome.plan_id, outcome.state
        ),
        None => println!("plan {} {}", outcome.plan_id, outcome.state),
    }
    for r in &outcome.results {
        match &r.error {
            None => {
                // Garden fights: the fight, the opponent chosen, and its result once known.
                let mut detail = String::new();
                if let Some(fight) = r.response.get("fight") {
                    detail.push_str(&format!(" · fight {fight}"));
                }
                if let Some(o) = r.response.get("opponent") {
                    detail.push_str(&format!(
                        " against {} (talent {})",
                        o["name"].as_str().unwrap_or("?"),
                        o["talent"]
                    ));
                }
                if r.response.pointer("/generated/status").is_some() {
                    detail.push_str(" · generated");
                }
                println!("  {}. ok{detail}", r.call + 1);
            }
            Some(e) => println!("  {}. failed: {e}", r.call + 1),
        }
        for u in r
            .response
            .get("level_ups")
            .and_then(serde_json::Value::as_array)
            .into_iter()
            .flatten()
        {
            println!(
                "     level-up: {} {} → {} (flagged for re-optimisation)",
                u["name"].as_str().unwrap_or("?"),
                u["from"],
                u["to"]
            );
        }
    }
    if let Some(why) = &outcome.stopped {
        println!("stopped: {why}");
    }
    if !outcome.loot.is_empty() {
        println!(
            "loot: {}",
            outcome
                .loot
                .iter()
                .map(|l| format!("{} {:+}", l.name, l.quantity))
                .collect::<Vec<_>>()
                .join(" · ")
        );
    }
    for u in &outcome.unlocks {
        println!(
            "unlocked: {}: {} (flagged for re-optimisation)",
            u.leek_name, u.reason
        );
    }
}

fn print_submitted(out: &Out, s: &Submitted) -> Result<()> {
    out.print(s, |s| {
        print_plan(&s.plan);
        match (&s.outcome, s.plan.saved, s.plan.calls.is_empty()) {
            (Some(o), _, _) => print_outcome(o),
            (None, _, true) => {}
            (None, true, false) => println!(
                "confirm within 15 minutes: lw plan confirm {} (or discard it)",
                s.plan.id
            ),
            (None, false, false) => println!("read-only: not saved, cannot be confirmed"),
        }
    })
}

fn print_optimization(out: &Out, o: &manager_core::Optimization) -> Result<()> {
    out.print(o, |o| {
        let e = &o.answer.evidence;
        println!(
            "{} ({}) · {}",
            o.leek_name,
            o.leek,
            if o.reasons.is_empty() {
                "not flagged".to_owned()
            } else {
                format!("flagged: {}", o.reasons.join(", "))
            }
        );
        println!("{} · {} fights in {} s", e.planner, e.fights, e.seconds);
        for p in &e.pools {
            println!("  opponents · {p}");
        }
        for p in &o.answer.proposals {
            println!(
                "  {:<9} {:<28} {:+7.1} Elo{}",
                p.tier,
                p.label,
                p.score,
                if p.validated { " · validated" } else { "" }
            );
        }
        for r in &e.results {
            println!("  {r}");
        }
        for n in &e.notes {
            println!("note: {n}");
        }
        match &o.submitted {
            Some(s) => {
                println!();
                print_plan(&s.plan);
                match (&s.outcome, s.plan.saved, s.plan.calls.is_empty()) {
                    (Some(outcome), _, _) => print_outcome(outcome),
                    (None, _, true) => {}
                    (None, true, false) => println!(
                        "confirm within 15 minutes: lw plan confirm {} (or discard it)",
                        s.plan.id
                    ),
                    (None, false, false) => {
                        println!("dry run: not saved, cannot be confirmed")
                    }
                }
            }
            None => println!("{}", o.message),
        }
    })
}

fn targets(m: &Manager, accounts: &Accounts) -> Vec<String> {
    if accounts.accounts.is_empty() {
        m.account_names()
    } else {
        accounts.accounts.iter().map(|a| a.to_lowercase()).collect()
    }
}

fn workspace_folder(m: &Manager, folder: Option<String>) -> Result<String> {
    folder
        .or_else(|| m.config().workspace.ai_folder.clone())
        .context("no folder: pass --folder or set [workspace] ai_folder")
}

async fn leek_id(m: &Manager, account: &str, leek: &str) -> Result<u64> {
    Ok(m.find_leek(account, leek).await?.id)
}

async fn submit(m: &Manager, out: &Out, request: Request) -> Result<()> {
    let s = m.submit(request).await?;
    print_submitted(out, &s)
}

fn read_build(path: &Path) -> Result<(String, String)> {
    let text =
        std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
    let name = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "build".to_owned());
    Ok((text, name))
}

/// Where the launch file goes: the user's runtime directory, else the temporary directory
/// (the file itself is readable by the user only).
fn launch_dir() -> PathBuf {
    std::env::var_os("XDG_RUNTIME_DIR")
        .filter(|d| !d.is_empty())
        .map(|d| PathBuf::from(d).join("leekwars-manager"))
        .unwrap_or_else(std::env::temp_dir)
}

/// Opens a file or URL with the desktop's default handler (best effort).
fn open_in_browser(target: &Path) -> std::io::Result<()> {
    use std::process::{Command, Stdio};
    let mut command = if cfg!(target_os = "macos") {
        Command::new("open")
    } else if cfg!(windows) {
        let mut c = Command::new("cmd");
        c.args(["/C", "start", ""]);
        c
    } else {
        Command::new("xdg-open")
    };
    command
        .arg(target)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(drop)
}

async fn serve(m: Manager, port: u16, no_open: bool, web_dir: Option<PathBuf>) -> Result<()> {
    let read_only = m.is_read_only();
    let options = manager_server::ServeOptions {
        addr: SocketAddr::from((Ipv4Addr::LOCALHOST, port)),
        web_dir: web_dir.or_else(manager_server::default_web_dir),
    };
    let server = manager_server::Server::bind(Arc::new(m), options).await?;
    println!(
        "leekwars-manager on {} ({}); Ctrl-C to stop",
        server.base_url(),
        if read_only {
            "read-only: plans are dry runs"
        } else {
            "every account write is a plan to confirm"
        }
    );
    if !server.serves_frontend() {
        eprintln!("note: the web frontend is not built (`just web`, or --web-dir); the API runs");
    }
    println!("one-time launch link: {}", server.launch_url());
    if !no_open {
        match server.write_launch_file(&launch_dir()) {
            Ok(file) => {
                if let Err(e) = open_in_browser(&file) {
                    eprintln!("could not open a browser ({e}): open the link above");
                }
            }
            Err(e) => eprintln!("could not write the launch file ({e}): open the link above"),
        }
    }
    server
        .run(async {
            let _ = tokio::signal::ctrl_c().await;
        })
        .await?;
    Ok(())
}

async fn run(cli: Cli) -> Result<()> {
    let paths = match &cli.home {
        Some(home) => Paths::under(home),
        None => Paths::for_user()?,
    };
    let builder = Manager::builder(paths).read_only(cli.read_only);
    #[cfg(feature = "lab")]
    let builder = builder.lab_optimizer();
    let m = builder.build()?;
    let out = Out { json: cli.json };
    if let Command::Serve {
        port,
        no_open,
        web_dir,
    } = cli.command
    {
        return serve(m, port, no_open, web_dir).await;
    }
    match cli.command {
        Command::Serve { .. } => unreachable!("handled above"),
        Command::Accounts { refresh } => {
            if refresh {
                let mut summaries = Vec::new();
                for name in m.account_names() {
                    summaries.push(m.account_summary(&name).await?);
                }
                out.print(&summaries, |s| {
                    for a in s {
                        println!(
                            "{:<12} farmer {} ({}) · {} habs · {} crystals · {} leeks",
                            a.name,
                            a.farmer_name,
                            a.farmer_id,
                            a.habs,
                            a.crystals,
                            a.leeks.len()
                        );
                    }
                })?;
            } else {
                out.print(&m.accounts(), |accounts| {
                    if accounts.is_empty() {
                        eprintln!(
                            "no account found: set LEEKWARS_TOKEN_<NAME> variables in the \
                             environment, or `env_file = \"/path/to/.env\"` in \
                             ~/.config/leekwars-manager/config.toml (or $LW_MANAGER_HOME), \
                             or add [accounts.<name>] tables there"
                        );
                    }
                    for a in accounts {
                        println!(
                            "{:<12} key: {:<4} tier: {:<8} session: {}",
                            a.name,
                            if a.has_key { "yes" } else { "no" },
                            a.key_scope,
                            if a.session_opt_in { "opted in" } else { "off" }
                        );
                    }
                })?;
            }
        }
        Command::Leeks(accounts) => {
            let mut summaries = Vec::new();
            for name in targets(&m, &accounts) {
                summaries.push(m.account_summary(&name).await?);
            }
            out.print(&summaries, |s| {
                for a in s {
                    println!("{} ({})", a.name, a.farmer_name);
                    for l in &a.leeks {
                        println!(
                            "  {:>7} {:<16} level {:<3} capital {:<4} talent {:<5} ai {}",
                            l.id,
                            l.name,
                            l.level,
                            l.capital,
                            l.talent,
                            l.ai_path.as_deref().unwrap_or("-")
                        );
                    }
                }
            })?;
        }
        Command::Loadout(LoadoutCmd::Show { leek, account }) => {
            let d = m.leek_detail(&account, &leek).await?;
            out.print(&d, |d| {
                println!(
                    "{} ({}) · level {} · unspent capital {} · talent {} · ai {}",
                    d.name,
                    d.id,
                    d.level,
                    d.capital,
                    d.talent,
                    d.ai_path.as_deref().unwrap_or("-")
                );
                for s in &d.stats {
                    println!(
                        "  {:<11} {:>5} ({:>5} with components)",
                        s.stat, s.base, s.total
                    );
                }
                let names = |items: &[manager_core::ItemLine]| {
                    items
                        .iter()
                        .map(|i| i.name.as_str())
                        .collect::<Vec<_>>()
                        .join(", ")
                };
                println!("weapons: {}", names(&d.weapons));
                println!("chips: {}", names(&d.chips));
                for (slot, c) in d.components.iter().enumerate() {
                    if let Some(c) = c {
                        let stats = c
                            .stats
                            .as_ref()
                            .map(|s| format!(" {s}"))
                            .unwrap_or_default();
                        println!("component {slot}: {}{stats}", c.name);
                    }
                }
                if let Some(l) = &d.loadout {
                    println!("\nloadout (lab-loadout format, capital inferred):\n{l}");
                }
                for r in &d.residual {
                    println!("unexplained: {} {:+}", r.stat, r.total);
                }
            })?;
        }
        Command::Loadout(LoadoutCmd::Apply {
            build,
            leek,
            account,
        }) => {
            let (text, name) = read_build(&build)?;
            let leek = leek_id(&m, &account, &leek).await?;
            submit(
                &m,
                &out,
                Request::LoadoutApply {
                    account,
                    leek,
                    build: text,
                    build_name: name,
                    evidence: None,
                },
            )
            .await?;
        }
        Command::Loadout(LoadoutCmd::Optimize {
            leek,
            account,
            tier,
            dry_run,
        }) => {
            let leek = leek_id(&m, &account, &leek).await?;
            eprintln!("re-optimising (fights run locally; this can take minutes)…");
            let o = m.optimize_leek(&account, leek, tier, dry_run).await?;
            print_optimization(&out, &o)?;
        }
        Command::Loadout(LoadoutCmd::Restat { leek, account }) => {
            let leek = leek_id(&m, &account, &leek).await?;
            submit(&m, &out, Request::Restat { account, leek }).await?;
        }
        Command::Loadout(LoadoutCmd::Capital {
            leek,
            account,
            stat,
        }) => {
            let leek = leek_id(&m, &account, &leek).await?;
            submit(
                &m,
                &out,
                Request::LeekCapital {
                    account,
                    leek,
                    stat,
                    evidence: None,
                },
            )
            .await?;
        }
        Command::Ai(AiCmd::Pull {
            accounts,
            folder,
            rebase,
        }) => {
            let folder = workspace_folder(&m, folder)?;
            let accounts = targets(&m, &accounts);
            submit(
                &m,
                &out,
                Request::AiPull {
                    accounts,
                    folder,
                    rebase,
                },
            )
            .await?;
        }
        Command::Ai(AiCmd::Status {
            accounts,
            folder,
            dir,
        }) => {
            let folder = workspace_folder(&m, folder)?;
            let dir = dir
                .or_else(|| m.config().workspace.ai_dir.clone())
                .context("no local tree: pass --dir or set [workspace] ai_dir")?;
            let status = m.ai_status(&targets(&m, &accounts), &folder, &dir).await?;
            out.print(&status, |status| {
                for s in status {
                    let verdict = if s.in_sync() { "in sync" } else { "differs" };
                    println!(
                        "{:<12} {}: {verdict} ({} same, {} differ, {} only local, {} only on the account)",
                        s.account,
                        s.folder,
                        s.same,
                        s.differs.len(),
                        s.only_local.len(),
                        s.only_remote.len()
                    );
                    for f in &s.differs {
                        println!("    ~ {f}");
                    }
                    for f in &s.only_local {
                        println!("    + {f}");
                    }
                    for f in &s.only_remote {
                        println!("    - {f}");
                    }
                }
            })?;
        }
        Command::Ai(AiCmd::Assign {
            ai_path,
            leek,
            account,
        }) => {
            let leek = leek_id(&m, &account, &leek).await?;
            submit(
                &m,
                &out,
                Request::AiAssign {
                    account,
                    leek,
                    ai_path,
                },
            )
            .await?;
        }
        Command::Inventory {
            account,
            equipped,
            lab,
        } => {
            let inv = m.inventory(&account, equipped).await?;
            if lab {
                println!("{}", serde_json::to_string_pretty(&inv.to_lab_json())?);
                return Ok(());
            }
            out.print(&inv, |inv| {
                println!(
                    "{}: {} habs · {} crystals · restat potions {} (admin {}) · alteration items {}",
                    inv.account,
                    inv.habs,
                    inv.crystals,
                    inv.restat_potions,
                    inv.admin_restat_potions,
                    inv.alteration_items
                );
                let mut by_list: BTreeMap<&str, Vec<&manager_core::Stack>> = BTreeMap::new();
                for s in &inv.stacks {
                    by_list.entry(s.list.as_str()).or_default().push(s);
                }
                for (list, stacks) in by_list {
                    println!("{list}:");
                    for s in stacks {
                        let worn = inv.equipped.get(&s.template).copied().unwrap_or(0);
                        let worn = if worn > 0 {
                            format!(" (+{worn} worn)")
                        } else {
                            String::new()
                        };
                        println!("  {:>5} × {} [{}]{worn}", s.quantity, s.name, s.template);
                    }
                }
            })?;
        }
        Command::Market(MarketCmd::List { account, search }) => {
            let lines = m.market(&account, search.as_deref()).await?;
            out.print(&lines, |lines| {
                for l in lines {
                    let price = match (l.habs, l.crystals) {
                        (Some(h), Some(c)) => format!("{h} habs / {c} crystals"),
                        (Some(h), None) => format!("{h} habs"),
                        (None, Some(c)) => format!("{c} crystals"),
                        (None, None) => "not sold".to_owned(),
                    };
                    println!("{:>5} {:<32} {price:<24} owned {}", l.id, l.name, l.owned);
                }
            })?;
        }
        Command::Market(MarketCmd::Buy {
            item,
            account,
            quantity,
            crystals,
        }) => {
            let item = m.item_id(&item).await?;
            let currency = if crystals {
                Currency::Crystals
            } else {
                Currency::Habs
            };
            submit(
                &m,
                &out,
                Request::MarketBuy {
                    account,
                    item,
                    quantity,
                    currency,
                },
            )
            .await?;
        }
        Command::Forge(ForgeCmd::Alter {
            component,
            alterations,
            account,
        }) => {
            let mut map = BTreeMap::new();
            for (id, n) in alterations {
                *map.entry(id).or_insert(0) += n;
            }
            submit(
                &m,
                &out,
                Request::ForgeAlter {
                    account,
                    component,
                    alterations: map.into_iter().collect(),
                },
            )
            .await?;
        }
        Command::Git(GitCmd::Clone {
            url,
            folder,
            account,
        }) => {
            submit(
                &m,
                &out,
                Request::GitClone {
                    account,
                    url,
                    folder,
                },
            )
            .await?;
        }
        Command::Git(GitCmd::Checkout {
            folder,
            branch,
            account,
        }) => {
            submit(
                &m,
                &out,
                Request::GitCheckout {
                    account,
                    folder,
                    branch,
                },
            )
            .await?;
        }
        Command::Git(GitCmd::Status { folder, account }) => {
            let status = m.git_status(&account, &folder).await?;
            println!("{}", serde_json::to_string_pretty(&status)?);
        }
        Command::Fight(cmd) => share::run(&m, &out, cmd).await?,
        Command::Daily(accounts) => {
            daily::run(
                &m,
                &out,
                daily::DailyCmd::Status(accounts),
                cli.home.as_deref(),
            )
            .await?
        }
        Command::Garden(cmd) => {
            daily::run(&m, &out, daily::DailyCmd::Garden(cmd), cli.home.as_deref()).await?
        }
        Command::Tournament(cmd) => {
            daily::run(
                &m,
                &out,
                daily::DailyCmd::Tournament(cmd),
                cli.home.as_deref(),
            )
            .await?
        }
        Command::Br(cmd) => {
            daily::run(&m, &out, daily::DailyCmd::Br(cmd), cli.home.as_deref()).await?
        }
        Command::Routine(cmd) => {
            daily::run(&m, &out, daily::DailyCmd::Routine(cmd), cli.home.as_deref()).await?
        }
        Command::Fights(FightsCmd::Harvest {
            accounts,
            dir,
            limit,
        }) => {
            let report = m
                .harvest_fights(
                    &targets(&m, &accounts),
                    dir.as_deref(),
                    limit.unwrap_or(usize::MAX),
                )
                .await?;
            out.print(&report, |r| {
                for a in &r.accounts {
                    println!(
                        "{:<12} {} finished fights, {} new",
                        a.account, a.seen, a.new
                    );
                }
                println!(
                    "{}: {} missing ({} queued by earlier runs), {} added, {} left for later, {} failed",
                    r.dir.display(),
                    r.missing,
                    r.queued,
                    r.added,
                    r.left,
                    r.failed.len()
                );
            })?;
        }
        Command::Plan(PlanCmd::List { all }) => {
            let plans = m.plans(all)?;
            out.print(&plans, |plans| {
                if plans.is_empty() {
                    println!("no plans");
                }
                for p in plans {
                    println!(
                        "{} {:<10} {:<14} {} · {} calls · {}",
                        p.id,
                        p.state.to_string(),
                        p.action,
                        p.accounts.join(","),
                        p.calls.len(),
                        p.changes.first().map_or_else(String::new, |c| format!(
                            "{}: {} → {}",
                            c.subject, c.before, c.after
                        ))
                    );
                }
            })?;
        }
        Command::Plan(PlanCmd::Show { id }) => {
            let plan = m.plan_by_id(&id)?;
            out.print(&plan, print_plan)?;
        }
        Command::Plan(PlanCmd::Confirm { id }) => {
            let outcome = m.confirm(&id).await?;
            out.print(&outcome, print_outcome)?;
            if outcome.state != manager_core::PlanState::Executed {
                bail!("plan {id} failed");
            }
        }
        Command::Plan(PlanCmd::Discard { id }) => {
            m.discard(&id)?;
            println!("plan {id} discarded");
        }
        Command::History { limit } => {
            let log = m.history(limit)?;
            out.print(&log, |log| {
                for e in log {
                    println!(
                        "{} {:<10} {:<14} {:<10} {}",
                        e.at,
                        e.event,
                        e.action,
                        e.plan_id.as_deref().unwrap_or("-"),
                        e.accounts.join(",")
                    );
                }
            })?;
        }
        Command::Session(SessionCmd::Login { account, login }) => {
            let password = Zeroizing::new(rpassword::prompt_password(format!(
                "password for {account}: "
            ))?);
            let status = match m
                .session_login(&account, login.as_deref(), password.clone(), None)
                .await
            {
                Err(CoreError::TwoFactorRequired) => {
                    let code = Zeroizing::new(rpassword::prompt_password("two-factor code: ")?);
                    m.session_login(&account, login.as_deref(), password, Some(&code))
                        .await?
                }
                other => other?,
            };
            out.print(&status, |s| {
                println!(
                    "{}: logged in as {}; session token kept in the OS keyring",
                    s.account,
                    s.farmer.as_deref().unwrap_or("?")
                );
            })?;
        }
        Command::Session(SessionCmd::Status { account }) => {
            let status = m.session_status(&account).await?;
            out.print(&status, |s| {
                let valid = match s.valid {
                    Some(true) => "valid",
                    Some(false) => "rejected by the site",
                    None => "-",
                };
                println!(
                    "{}: opted in: {} · stored: {} · {valid}{}",
                    s.account,
                    s.opted_in,
                    s.stored,
                    s.farmer
                        .as_deref()
                        .map(|f| format!(" ({f})"))
                        .unwrap_or_default()
                );
            })?;
        }
        Command::Session(SessionCmd::Logout { account }) => {
            let status = m.session_logout(&account).await?;
            out.print(&status, |s| println!("{}: logged out", s.account))?;
        }
    }
    Ok(())
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(r) => r,
        Err(e) => {
            eprintln!("error: {e}");
            return ExitCode::FAILURE;
        }
    };
    match runtime.block_on(run(cli)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e:#}");
            ExitCode::FAILURE
        }
    }
}
