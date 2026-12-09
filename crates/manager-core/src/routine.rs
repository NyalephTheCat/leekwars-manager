//! Routines: named sequences of actions from the config (`[[routine]]`), run through plans.
//!
//! Each step expands into requests (one per account, leek or composition), and each request
//! is planned like any other. A plan a pre-approval covers runs at once (the core's
//! [`Manager::submit`]); any other plan stays pending for the user (`lw plan confirm`), or,
//! with [`RunOptions::unattended`], is not even stored. A routine runs once per day (in the
//! `[daily] timezone`): what each item did is recorded, so a second run the same day skips
//! what is done, launches only the garden fights still missing and reuses the plans still
//! pending. The fight harvest is a step too (a local write; reads only on the site).
//!
//! Scheduling is left to the system: [`timer_units`] writes a systemd user timer.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use manager_store::{
    All, FightCount, PlanState, Portion, Routine, RoutineEvent, RoutineRunRow, RoutineStep,
};
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::error::{Error, Result};
use crate::features::boss::{BossChoice, DEFAULT_MIN_WIN};
use crate::features::garden::{FightTarget, OpponentPolicy, Pacing, fights_started};
use crate::features::loot::{LootLine, Unlock};
use crate::features::reopt::{self, PLANNER_MISSING, ProposedChange};
use crate::features::tournament::{BR_MIN_LEVEL, Entrant};
use crate::manager::Manager;
use crate::plan::Request;

/// The actions a routine step can have.
pub const STEP_ACTIONS: [&str; 11] = [
    "garden.fight",
    "garden.boss",
    "loadout.optimize",
    "garden.buy_fights",
    "leek.capital",
    "tournament.register",
    "tournament.unregister",
    "br.register",
    "br.unregister",
    "ai.pull",
    "fights.harvest",
];

/// How a routine is run.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunOptions {
    /// Compute the plans without storing or sending anything (also when read-only).
    #[serde(default)]
    pub dry_run: bool,
    /// Plan only what a pre-approval covers (for timers: nobody is there to confirm).
    #[serde(default)]
    pub unattended: bool,
    /// Ignore what already ran today.
    #[serde(default)]
    pub force: bool,
}

/// What became of an item of a routine step.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ItemState {
    /// Planned and run under a pre-approval.
    Executed,
    /// Run under a pre-approval; a call failed (the rest was not sent).
    Failed,
    /// Planned and waiting for the user's confirmation.
    Pending,
    /// Dry run: a pre-approval covers it, it would run.
    WouldRun,
    /// Not covered by a pre-approval: needs the user (dry runs, unattended runs).
    NeedsApproval,
    /// Nothing to do (already in the wanted state, no fight left).
    Nothing,
    /// Already done today.
    Done,
    /// Planning refused it (rules, means, credentials).
    Refused,
    /// Something failed (the site, local state).
    Error,
    /// Fights harvested into the corpus.
    Harvested,
}

impl ItemState {
    /// The name in reports and the store.
    pub fn as_str(self) -> &'static str {
        match self {
            ItemState::Executed => "executed",
            ItemState::Failed => "failed",
            ItemState::Pending => "pending",
            ItemState::WouldRun => "would_run",
            ItemState::NeedsApproval => "needs_approval",
            ItemState::Nothing => "nothing",
            ItemState::Done => "done",
            ItemState::Refused => "refused",
            ItemState::Error => "error",
            ItemState::Harvested => "harvested",
        }
    }
}

/// One item of a step: a request (or the harvest) and what became of it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ItemReport {
    /// Key (step index and what it acts on), stable from day to day.
    pub item: String,
    /// Account, if the item has one.
    pub account: Option<String>,
    /// What it does.
    pub title: String,
    /// What became of it.
    pub state: ItemState,
    /// The plan, if one was made (`dry-…` in dry runs).
    pub plan_id: Option<String>,
    /// The pre-approval covering it.
    pub preapproval: Option<String>,
    /// Garden fights started (or that would start, in dry runs).
    pub fights: u32,
    /// Details.
    pub message: Option<String>,
}

/// One step of a run.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StepReport {
    /// Index in the routine.
    pub index: usize,
    /// Action.
    pub action: String,
    /// Label (the step's name, or a summary).
    pub label: String,
    /// Its items.
    pub items: Vec<ItemReport>,
    /// What went wrong before any item, if anything.
    pub error: Option<String>,
    /// Garden steps: how each account's fights were shared out.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub distributions: Vec<Distribution>,
}

/// How a garden step shares out an account's solo and farmer fights (`behavior`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Behavior {
    /// Every fight to one leek (the first of `leeks` the account has).
    Solo,
    /// Every fight to the farmer.
    Farmer,
    /// Shared by the leeks (by `weights`, 1 each by default).
    SoloBalanced,
    /// Shared by the leeks and the farmer (by `weights`).
    Balanced,
    /// To the leeks below the highest level, the lowest first (shares by level gap); once
    /// the levels are equal, as `balanced`.
    Equalize,
    /// The counts of `todo`, per leek and for the farmer.
    Todolist,
}

impl Behavior {
    /// Every behavior.
    pub const ALL: [Behavior; 6] = [
        Behavior::Solo,
        Behavior::Farmer,
        Behavior::SoloBalanced,
        Behavior::Balanced,
        Behavior::Equalize,
        Behavior::Todolist,
    ];

    /// The name in configs.
    pub fn as_str(self) -> &'static str {
        match self {
            Behavior::Solo => "solo",
            Behavior::Farmer => "farmer",
            Behavior::SoloBalanced => "solo_balanced",
            Behavior::Balanced => "balanced",
            Behavior::Equalize => "equalize",
            Behavior::Todolist => "todolist",
        }
    }

    fn weighted(self) -> bool {
        matches!(
            self,
            Behavior::SoloBalanced | Behavior::Balanced | Behavior::Equalize
        )
    }

    fn with_farmer(self) -> bool {
        matches!(
            self,
            Behavior::Farmer | Behavior::Balanced | Behavior::Equalize | Behavior::Todolist
        )
    }
}

impl std::str::FromStr for Behavior {
    type Err = String;
    fn from_str(s: &str) -> std::result::Result<Self, String> {
        Behavior::ALL
            .into_iter()
            .find(|b| b.as_str() == s)
            .ok_or_else(|| {
                format!(
                    "unknown behavior `{s}` ({})",
                    Behavior::ALL.map(Behavior::as_str).join(", ")
                )
            })
    }
}

/// Fights of one kind for one fighter, in a [`Distribution`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Share {
    /// `solo`, `farmer` or `team`.
    pub kind: String,
    /// The leek, farmer or composition.
    pub name: String,
    /// Its level, if known (leeks).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub level: Option<u16>,
    /// Fights to start now.
    pub fights: u32,
}

/// How a garden step shares out one account's fights.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Distribution {
    /// Account.
    pub account: String,
    /// The behavior (`solo`, `balanced`, …) or the step's `target`.
    pub behavior: String,
    /// Solo and farmer fights left on the site.
    pub fights_left: u32,
    /// Of which kept unspent.
    pub keep: u32,
    /// Of which reserved for the battle royale and boss fights (`keep_for`).
    #[serde(default)]
    pub reserved: u32,
    /// Fights per fighter.
    pub shares: Vec<Share>,
    /// How the shares were decided, when it is not obvious.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

/// Splits `total` by weights (largest remainders; ties to the first), e.g. 10 by 2:1:1 is
/// 5, 3, 2.
pub fn split(total: u32, weights: &[u32]) -> Vec<u32> {
    let sum: u64 = weights.iter().map(|&w| u64::from(w)).sum();
    if sum == 0 {
        return vec![0; weights.len()];
    }
    let exact: Vec<(u64, u64)> = weights
        .iter()
        .map(|&w| {
            let x = u64::from(total) * u64::from(w);
            (x / sum, x % sum)
        })
        .collect();
    let mut out: Vec<u32> = exact
        .iter()
        .map(|&(q, _)| u32::try_from(q).unwrap_or(u32::MAX))
        .collect();
    let given: u32 = out.iter().sum();
    let mut order: Vec<usize> = (0..weights.len()).filter(|&i| weights[i] > 0).collect();
    order.sort_by(|&a, &b| exact[b].1.cmp(&exact[a].1).then(a.cmp(&b)));
    for &i in order
        .iter()
        .cycle()
        .take(total.saturating_sub(given) as usize)
    {
        out[i] += 1;
    }
    out
}

/// A leek as a garden behavior sees it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fighter {
    /// Leek id.
    pub id: u64,
    /// Name.
    pub name: String,
    /// Level.
    pub level: u16,
    /// Level-locked: at the maximum level or with its experience blocked (`xp_blocked`).
    /// `equalize` gives it no catch-up fights.
    pub locked: bool,
}

/// The maximum leek level: a leek there cannot level up.
pub const MAX_LEVEL: u16 = 301;

/// What a behavior gives each leek and the farmer.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Allocation {
    /// Fights per leek, in the order of the leeks given.
    pub leeks: Vec<u32>,
    /// Fights for the farmer.
    pub farmer: u32,
    /// How it was decided.
    pub note: Option<String>,
}

/// Whether a `weights` or `todo` key names a leek (by name, any case, or id).
fn names(key: &str, leek: &Fighter) -> bool {
    key == leek.id.to_string() || key.eq_ignore_ascii_case(&leek.name)
}

/// Shares `budget` fights between `leeks` and the farmer by a behavior. `weights` and `todo`
/// are the step's (keys: leek names or ids, `farmer`); `todo` counts are what is still to do
/// today. `farmer_open`: farmer fights are open to the account (else `balanced` leaves the
/// farmer out). `solo` gives everything to the first leek given.
pub fn distribute(
    behavior: Behavior,
    budget: u32,
    leeks: &[Fighter],
    farmer_open: bool,
    weights: &BTreeMap<String, u32>,
    todo: &BTreeMap<String, u32>,
) -> Allocation {
    let weight = |leek: &Fighter| {
        weights
            .iter()
            .find(|(k, _)| names(k, leek))
            .map_or(1, |(_, &w)| w)
    };
    let farmer_weight = weights.get("farmer").copied().unwrap_or(1);
    let mut plan = Allocation {
        leeks: vec![0; leeks.len()],
        ..Allocation::default()
    };
    let shared = |plan: &mut Allocation, leek_weights: Vec<u32>, farmer: Option<u32>| {
        let mut w = leek_weights;
        if let Some(f) = farmer {
            w.push(f);
        }
        let mut shares = split(budget, &w);
        if farmer.is_some() {
            plan.farmer = shares.pop().unwrap_or(0);
        }
        plan.leeks = shares;
    };
    match behavior {
        Behavior::Solo => {
            if let Some(first) = plan.leeks.first_mut() {
                *first = budget;
            }
        }
        Behavior::Farmer => plan.farmer = budget,
        Behavior::SoloBalanced => shared(&mut plan, leeks.iter().map(weight).collect(), None),
        Behavior::Balanced => {
            if !farmer_open {
                plan.note = Some("farmer fights are not open: the leeks share them".into());
            }
            shared(
                &mut plan,
                leeks.iter().map(weight).collect(),
                farmer_open.then_some(farmer_weight),
            );
        }
        Behavior::Equalize => {
            // Level-locked leeks (maximum level, blocked experience) cannot catch up: they
            // get no catch-up fights and do not hold the others back.
            let top = leeks.iter().map(|l| l.level).max().unwrap_or(0);
            let gaps: Vec<u32> = leeks
                .iter()
                .map(|l| {
                    if l.locked {
                        0
                    } else {
                        u32::from(top - l.level)
                    }
                })
                .collect();
            if gaps.iter().any(|&g| g > 0) {
                plan.note = Some(format!(
                    "levels {}: the lowest first, until level {top}",
                    leeks
                        .iter()
                        .map(|l| format!(
                            "{} L{}{}",
                            l.name,
                            l.level,
                            if l.locked { " (locked)" } else { "" }
                        ))
                        .collect::<Vec<_>>()
                        .join(", ")
                ));
                shared(&mut plan, gaps, None);
            } else {
                plan.note = Some(if leeks.iter().all(|l| l.locked) {
                    "every leek is level-locked: balanced".to_owned()
                } else {
                    format!("the leeks that can level are at level {top}: balanced")
                });
                shared(
                    &mut plan,
                    leeks.iter().map(weight).collect(),
                    farmer_open.then_some(farmer_weight),
                );
            }
        }
        Behavior::Todolist => {
            let mut rest = budget;
            let mut asked = 0u32;
            for (i, leek) in leeks.iter().enumerate() {
                let want = todo
                    .iter()
                    .find(|(k, _)| names(k, leek))
                    .map_or(0, |(_, &n)| n);
                asked = asked.saturating_add(want);
                plan.leeks[i] = want.min(rest);
                rest -= plan.leeks[i];
            }
            let want = todo.get("farmer").copied().unwrap_or(0);
            asked = asked.saturating_add(want);
            plan.farmer = want.min(rest);
            rest -= plan.farmer;
            if asked > budget - rest {
                plan.note = Some(format!(
                    "the list asks for {asked} more fights; {budget} available"
                ));
            }
        }
    }
    plan
}

/// Counts of a run.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunTotals {
    /// Plans run.
    pub executed: usize,
    /// Plans that failed.
    pub failed: usize,
    /// Plans waiting for the user.
    pub pending: usize,
    /// Dry run: plans a pre-approval covers.
    pub would_run: usize,
    /// Items needing the user.
    pub needs_approval: usize,
    /// Items with nothing to do.
    pub nothing: usize,
    /// Items already done today.
    pub done: usize,
    /// Items refused at planning.
    pub refused: usize,
    /// Items that failed to read or plan, and steps that failed.
    pub errors: usize,
    /// Garden fights started (or that would start).
    pub fights: u32,
    /// Fights harvested into the corpus.
    pub harvested: usize,
}

/// The report of a routine run.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RoutineReport {
    /// Routine.
    pub routine: String,
    /// Day it ran for (`YYYY-MM-DD` in the `[daily] timezone`).
    pub day: String,
    /// Nothing was stored or sent.
    pub dry_run: bool,
    /// Only pre-approved plans were made.
    pub unattended: bool,
    /// Start (Unix seconds).
    pub started_at: i64,
    /// End (Unix seconds).
    pub finished_at: i64,
    /// Steps.
    pub steps: Vec<StepReport>,
    /// Counts.
    pub totals: RunTotals,
    /// Leeks that levelled up in the run's fights.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub level_ups: Vec<LevelUp>,
    /// What the accounts' possessions gained or lost over the run (fights' drops, and
    /// whatever else the run's plans bought or used).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub loot: Vec<LootLine>,
    /// What the run made usable (new items, possible crafts), per leek: these leeks are
    /// flagged for re-optimisation.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unlocks: Vec<Unlock>,
}

/// A leek that levelled up in a fight of the run.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LevelUp {
    /// Account.
    pub account: String,
    /// Leek id.
    pub leek: u64,
    /// Leek name.
    pub name: String,
    /// Level before.
    pub from: u16,
    /// Level after.
    pub to: u16,
}

impl RoutineReport {
    /// Nothing failed (refusals and items left for the user are not failures).
    pub fn ok(&self) -> bool {
        self.totals.failed == 0 && self.totals.errors == 0
    }
}

/// A step as listed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StepInfo {
    /// Index.
    pub index: usize,
    /// Action.
    pub action: String,
    /// Label.
    pub label: String,
    /// The step's options, in words.
    pub summary: String,
}

/// A past run, in short.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunSummary {
    /// Day.
    pub day: String,
    /// Start.
    pub started_at: i64,
    /// End.
    pub finished_at: i64,
    /// Only pre-approved plans were made.
    pub unattended: bool,
    /// Counts.
    pub totals: RunTotals,
}

/// A routine of the config.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RoutineInfo {
    /// Name.
    pub name: String,
    /// What it is for.
    pub description: Option<String>,
    /// Steps.
    pub steps: Vec<StepInfo>,
    /// What is wrong with it (it does not run until fixed).
    pub problems: Vec<String>,
    /// Its last runs, newest first.
    pub runs: Vec<RunSummary>,
}

fn step_label(index: usize, step: &RoutineStep) -> String {
    step.name
        .clone()
        .unwrap_or_else(|| format!("{} {}", index + 1, step.action))
}

fn list(items: &[String]) -> String {
    if items.is_empty() || items.iter().any(|a| a == "*") {
        "all".to_owned()
    } else {
        items.join(", ")
    }
}

fn pairs(map: &BTreeMap<String, u32>) -> String {
    map.iter()
        .map(|(k, v)| format!("{k} {v}"))
        .collect::<Vec<_>>()
        .join(", ")
}

fn garden_summary(step: &RoutineStep, accounts: &str) -> String {
    let mut parts = Vec::new();
    let behavior = step.behavior.as_deref();
    let target = step.target.as_deref().unwrap_or("solo");
    match behavior {
        Some(b) => {
            let mut what = b.to_owned();
            if !step.weights.is_empty() {
                what.push_str(&format!(" (weights {})", pairs(&step.weights)));
            }
            if !step.todo.is_empty() {
                what.push_str(&format!(" ({})", pairs(&step.todo)));
            }
            parts.push(what);
            if b != "todolist" {
                parts.push(match step.fights {
                    None | Some(FightCount::All(_)) => "all remaining fights".to_owned(),
                    Some(FightCount::Count(n)) => format!("{n} fights per account"),
                });
            }
        }
        None => {
            parts.push(target.to_owned());
            let per = match (target, step.fights) {
                ("solo", Some(FightCount::Count(_))) => " per leek",
                ("team", Some(FightCount::Count(_))) => " per composition",
                _ => "",
            };
            parts.push(match step.fights {
                None | Some(FightCount::All(_)) => "all remaining fights".to_owned(),
                Some(FightCount::Count(n)) => format!("{n} fights{per}"),
            });
        }
    }
    if let Some(k) = step.keep
        && let Some(last) = parts.last_mut()
    {
        last.push_str(&format!(" (keep {k})"));
    }
    if let Some(k) = &step.keep_for
        && !k.is_empty()
    {
        parts.push(format!(
            "reserved: {}",
            reserves_text(k.br.unwrap_or(0), k.boss.unwrap_or(0))
        ));
    }
    if step.team {
        parts.push(format!(
            "and team fights{}{}",
            step.team_share
                .map(|s| format!(" ({s} of them)"))
                .unwrap_or_default(),
            step.team_keep
                .map(|k| format!(" (keep {k})"))
                .unwrap_or_default()
        ));
    } else if target == "team" {
        if let Some(k) = step.team_keep {
            parts.push(format!("team keep {k}"));
        }
        if let Some(share) = step.team_share {
            parts.push(format!("team share {share}"));
        }
    }
    parts.push(format!(
        "opponents: {}",
        step.policy.as_deref().unwrap_or("weakest")
    ));
    if step.policy.as_deref() != Some("batch") {
        parts.push(pacing_text(step));
    }
    parts.push(accounts.to_owned());
    if behavior.is_some_and(|b| b != "farmer") || (behavior.is_none() && target == "solo") {
        parts.push(format!("leeks: {}", list(&step.leeks)));
    }
    parts.join(" · ")
}

/// `br 2, boss 5`.
fn reserves_text(br: u32, boss: u32) -> String {
    let mut parts = Vec::new();
    if br > 0 {
        parts.push(format!("battle royale {br}"));
    }
    if boss > 0 {
        parts.push(format!("boss {boss}"));
    }
    if parts.is_empty() {
        "none".to_owned()
    } else {
        parts.join(", ")
    }
}

fn pacing_text(step: &RoutineStep) -> String {
    let pacing = step.pacing.as_deref().unwrap_or("wait");
    if pacing == "wait" && step.stop_on_level_up != Some(false) {
        "pacing: wait (stop on level-up)".to_owned()
    } else {
        format!("pacing: {pacing}")
    }
}

fn step_summary(step: &RoutineStep) -> String {
    let accounts = format!("accounts: {}", list(&step.accounts));
    match step.action.as_str() {
        "garden.fight" => garden_summary(step, &accounts),
        "garden.buy_fights" => format!("the 50-fight pack for habs · {accounts}"),
        "garden.boss" => format!(
            "{} · bosses: {} · at least {} to win · {} · {}{accounts} · leeks: {}",
            match step.fights {
                None => "1 boss fight per account".to_owned(),
                Some(FightCount::Count(n)) => format!("{n} boss fights per account"),
                Some(FightCount::All(_)) => "every garden fight left on bosses".to_owned(),
            },
            list(&step.bosses),
            step.min_win.map_or_else(
                || format!("{:.0}%", DEFAULT_MIN_WIN * 100.0),
                |p| p.to_string()
            ),
            pacing_text(step),
            step.keep
                .map(|k| format!("keep {k} · "))
                .unwrap_or_default(),
            list(&step.leeks)
        ),
        "loadout.optimize" => format!(
            "re-optimise the flagged leeks (level-ups, new items) · {accounts} · leeks: {}",
            list(&step.leeks)
        ),
        "leek.capital" => format!(
            "unspent capital → {} · {accounts} · leeks: {}",
            step.stat.as_deref().unwrap_or("?"),
            list(&step.leeks)
        ),
        "tournament.register" | "tournament.unregister" => format!(
            "{} · {accounts} · leeks: {}",
            if step.entrants.is_empty() {
                "leeks, farmer, teams".to_owned()
            } else {
                step.entrants.join(", ")
            },
            list(&step.leeks)
        ),
        "br.register" | "br.unregister" => {
            format!("{accounts} · leeks: {}", list(&step.leeks))
        }
        "ai.pull" => format!(
            "folder {} · {}{accounts}",
            step.folder.as_deref().unwrap_or("[workspace] ai_folder"),
            if step.rebase { "rebase · " } else { "" }
        ),
        "fights.harvest" => format!(
            "{accounts} · {}",
            step.limit.map_or_else(
                || "every missing fight".to_owned(),
                |l| format!("at most {l} fights")
            )
        ),
        _ => accounts,
    }
}

/// What is wrong with a `garden.fight` step's options.
fn check_garden(step: &RoutineStep) -> Vec<String> {
    let mut problems = Vec::new();
    let target = step.target.as_deref().unwrap_or("solo");
    if !matches!(target, "solo" | "farmer" | "team") {
        problems.push(format!("target `{target}` (solo, farmer, team)"));
    }
    if let Some(policy) = &step.policy
        && let Err(e) = policy.parse::<OpponentPolicy>()
    {
        problems.push(e);
    }
    if let Some(pacing) = &step.pacing {
        if let Err(e) = pacing.parse::<Pacing>() {
            problems.push(e);
        } else if step.policy.as_deref() == Some("batch") {
            problems.push("`pacing` does not apply to batch fights (the site runs them)".into());
        }
    }
    if step.fights == Some(FightCount::Count(0)) {
        problems.push("0 fights".into());
    }
    if step.team && target == "team" {
        problems.push(
            "`team = true` adds team fights to solo or farmer fights; `target = \"team\"` already starts them".into(),
        );
    }
    if step.team_keep.is_some() && !step.team && target != "team" {
        problems.push("`team_keep` applies with `team = true` or `target = \"team\"`".into());
    }
    if step.team_share.is_some() {
        if !step.team && target != "team" {
            problems.push("`team_share` applies with `team = true` or `target = \"team\"`".into());
        } else if target == "team" && matches!(step.fights, Some(FightCount::Count(_))) {
            problems.push(
                "give `fights` (team fights per composition) or `team_share`, not both".into(),
            );
        }
    }
    if step.stop_on_level_up == Some(true)
        && (step.pacing.as_deref() == Some("fast") || step.policy.as_deref() == Some("batch"))
    {
        problems.push(
            "`stop_on_level_up` needs `pacing = \"wait\"` (each fight's result is read)".into(),
        );
    }
    let Some(behavior) = &step.behavior else {
        if target != "solo" && !step.leeks.is_empty() {
            problems.push("`leeks` applies to solo fights only".into());
        }
        if !step.weights.is_empty() {
            problems.push(
                "`weights` applies with a `behavior` (solo_balanced, balanced, equalize)".into(),
            );
        }
        if !step.todo.is_empty() {
            problems.push("`todo` applies with `behavior = \"todolist\"`".into());
        }
        return problems;
    };
    let behavior: Behavior = match behavior.parse() {
        Ok(b) => b,
        Err(e) => {
            problems.push(e);
            return problems;
        }
    };
    if step.target.is_some() {
        problems.push(
            "give `behavior` or `target`, not both (use `team = true` for team fights)".into(),
        );
    }
    let name = behavior.as_str();
    if behavior.weighted() {
        if !step.weights.is_empty() && step.weights.values().all(|&w| w == 0) {
            problems.push("every weight is 0".into());
        }
        if behavior == Behavior::SoloBalanced && step.weights.contains_key("farmer") {
            problems.push(
                "solo_balanced leaves the farmer out: no `farmer` weight (use balanced)".into(),
            );
        }
    } else if !step.weights.is_empty() {
        problems.push(format!(
            "`weights` does not apply to {name} (solo_balanced, balanced, equalize)"
        ));
    }
    if behavior == Behavior::Todolist {
        if step.todo.is_empty() {
            problems.push(
                "todolist needs `todo` (e.g. todo = { farmer = 20, \"MyLeek\" = 30 })".into(),
            );
        }
        if step.fights.is_some() {
            problems.push("todolist takes its counts from `todo`, not `fights`".into());
        }
    } else if !step.todo.is_empty() {
        problems.push(format!("`todo` does not apply to {name}"));
    }
    if behavior == Behavior::Solo && (step.leeks.is_empty() || step.leeks.iter().any(|l| l == "*"))
    {
        problems.push(
            "solo needs `leeks` naming the leek (the first one an account has fights)".into(),
        );
    }
    if behavior == Behavior::Farmer && !step.leeks.is_empty() {
        problems.push("`leeks` does not apply to farmer".into());
    }
    if !behavior.with_farmer() && step.todo.contains_key("farmer") {
        problems.push(format!("{name} has no farmer fights"));
    }
    problems
}

/// What is wrong with a `garden.boss` step's options.
fn check_boss(step: &RoutineStep) -> Vec<String> {
    let mut problems = Vec::new();
    if let Some(Portion::Count(_)) = step.min_win {
        problems
            .push("`min_win` is a probability: a fraction (0.8) or a percentage (\"80%\")".into());
    }
    if step.fights == Some(FightCount::Count(0)) {
        problems.push("0 fights".into());
    }
    if let Some(pacing) = &step.pacing {
        if let Err(e) = pacing.parse::<Pacing>() {
            problems.push(e);
        } else if pacing == "fast" && step.stop_on_level_up == Some(true) {
            problems.push(
                "`stop_on_level_up` needs `pacing = \"wait\"` (each fight's result is read)".into(),
            );
        }
    }
    problems
}

/// What is wrong with a routine (empty when it can run).
pub fn check_routine(routine: &Routine) -> Vec<String> {
    let mut problems = Vec::new();
    if routine.name.is_empty()
        || !routine
            .name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        problems.push(format!(
            "name `{}`: use letters, digits, `-` and `_`",
            routine.name
        ));
    }
    if routine.steps.is_empty() {
        problems.push("no step".into());
    }
    for (i, step) in routine.steps.iter().enumerate() {
        let at = format!("step {} ({})", i + 1, step.action);
        let action = step.action.as_str();
        if !STEP_ACTIONS.contains(&action) {
            problems.push(format!(
                "{at}: unknown action (one of {})",
                STEP_ACTIONS.join(", ")
            ));
            continue;
        }
        let garden = action == "garden.fight";
        let boss = action == "garden.boss";
        let fights = garden || boss;
        let tournament = action.starts_with("tournament.");
        let mut not_for = |set: bool, option: &str| {
            if set {
                problems.push(format!("{at}: `{option}` does not apply"));
            }
        };
        not_for(!garden && step.target.is_some(), "target");
        not_for(!fights && step.fights.is_some(), "fights");
        not_for(!fights && step.keep.is_some(), "keep");
        not_for(!garden && step.policy.is_some(), "policy");
        not_for(!garden && step.behavior.is_some(), "behavior");
        not_for(!garden && !step.weights.is_empty(), "weights");
        not_for(!garden && !step.todo.is_empty(), "todo");
        not_for(!garden && step.team, "team");
        not_for(!garden && step.team_keep.is_some(), "team_keep");
        not_for(!garden && step.team_share.is_some(), "team_share");
        not_for(!garden && step.keep_for.is_some(), "keep_for");
        not_for(!fights && step.pacing.is_some(), "pacing");
        not_for(
            !fights && step.stop_on_level_up.is_some(),
            "stop_on_level_up",
        );
        not_for(!boss && !step.bosses.is_empty(), "bosses");
        not_for(!boss && step.min_win.is_some(), "min_win");
        not_for(action != "leek.capital" && step.stat.is_some(), "stat");
        not_for(!tournament && !step.entrants.is_empty(), "entrants");
        not_for(action != "ai.pull" && step.folder.is_some(), "folder");
        not_for(action != "ai.pull" && step.rebase, "rebase");
        not_for(action != "fights.harvest" && step.limit.is_some(), "limit");
        not_for(
            matches!(action, "ai.pull" | "fights.harvest" | "garden.buy_fights")
                && !step.leeks.is_empty(),
            "leeks",
        );
        if garden {
            problems.extend(check_garden(step).into_iter().map(|p| format!("{at}: {p}")));
        }
        if boss {
            problems.extend(check_boss(step).into_iter().map(|p| format!("{at}: {p}")));
        }
        if action == "leek.capital" {
            match step.stat.as_deref() {
                None => problems.push(format!(
                    "{at}: `stat` is required (the characteristic the capital goes to)"
                )),
                Some(stat) if stat.parse::<leekwars_data::Stat>().is_err() => {
                    problems.push(format!(
                        "{at}: unknown characteristic `{stat}` ({})",
                        leekwars_data::Stat::ALL.map(|s| s.api_name()).join(", ")
                    ));
                }
                Some(_) => {}
            }
        }
        for e in &step.entrants {
            if !matches!(e.as_str(), "leeks" | "farmer" | "teams") {
                problems.push(format!("{at}: entrant `{e}` (leeks, farmer, teams)"));
            }
        }
    }
    problems
}

/// The calendar day (`YYYY-MM-DD`) of a time in a time zone.
pub fn day_of(now: i64, timezone: &str) -> Result<String> {
    let tz = jiff::tz::TimeZone::get(timezone)
        .map_err(|e| Error::Config(format!("[daily] timezone `{timezone}`: {e}")))?;
    let ts = jiff::Timestamp::from_second(now).map_err(|e| Error::Config(e.to_string()))?;
    Ok(ts.to_zoned(tz).date().to_string())
}

/// The start (Unix seconds) of the calendar day of a time in a time zone.
pub fn day_start(now: i64, timezone: &str) -> Result<i64> {
    let tz = jiff::tz::TimeZone::get(timezone)
        .map_err(|e| Error::Config(format!("[daily] timezone `{timezone}`: {e}")))?;
    let ts = jiff::Timestamp::from_second(now).map_err(|e| Error::Config(e.to_string()))?;
    let start = ts
        .to_zoned(tz)
        .start_of_day()
        .map_err(|e| Error::Config(e.to_string()))?;
    Ok(start.timestamp().as_second())
}

/// What a step needs from the store about today.
#[derive(Default)]
struct Today {
    /// Fights started per item.
    fights: BTreeMap<String, u32>,
    /// Items executed today.
    executed: BTreeSet<String>,
    /// The last pending plan per item.
    pending: BTreeMap<String, String>,
}

impl Today {
    fn from_events(events: &[RoutineEvent]) -> Today {
        let mut t = Today::default();
        for e in events {
            *t.fights.entry(e.item.clone()).or_default() += e.fights;
            match e.state.as_str() {
                "executed" => {
                    t.executed.insert(e.item.clone());
                    t.pending.remove(&e.item);
                }
                "pending" => {
                    if let Some(id) = &e.plan_id {
                        t.pending.insert(e.item.clone(), id.clone());
                    }
                }
                _ => {
                    t.pending.remove(&e.item);
                }
            }
        }
        t
    }
}

struct Run<'a> {
    m: &'a Manager,
    routine: String,
    day: String,
    options: RunOptions,
    today: Today,
    /// Fights harvested into the corpus.
    harvested: std::sync::atomic::AtomicUsize,
    /// Leeks that levelled up in this run: (account, leek) → (name, from, to).
    leveled: std::sync::Mutex<Leveled>,
    /// The loot of the fight plans the run executed.
    loot: std::sync::Mutex<Vec<LootLine>>,
    /// What they unlocked.
    unlocks: std::sync::Mutex<Vec<Unlock>>,
}

/// Leeks that levelled up in a run: (account, leek) → (name, from, to).
type Leveled = BTreeMap<(String, u64), (String, u16, u16)>;

fn refusal(e: &Error) -> bool {
    matches!(
        e,
        Error::Refused(_)
            | Error::UnknownLeek { .. }
            | Error::UnknownAccount(_)
            | Error::NeedsScope { .. }
            | Error::NoSession(_)
            | Error::NoKey(_)
            | Error::FeatureDisabled { .. }
            | Error::Config(_)
    )
}

impl Run<'_> {
    fn item(&self, item: String, account: Option<&str>, title: String) -> ItemReport {
        ItemReport {
            item,
            account: account.map(str::to_owned),
            title,
            state: ItemState::Nothing,
            plan_id: None,
            preapproval: None,
            fights: 0,
            message: None,
        }
    }

    fn record(&self, r: &ItemReport) -> Result<()> {
        if self.options.dry_run {
            return Ok(());
        }
        let state = match r.state {
            // Only what the store needs to make the next run of the day idempotent.
            ItemState::Done => return Ok(()),
            s => s.as_str(),
        };
        self.m.store().add_routine_event(&RoutineEvent {
            routine: self.routine.clone(),
            day: self.day.clone(),
            item: r.item.clone(),
            state: state.to_owned(),
            plan_id: r.plan_id.clone(),
            fights: if r.state == ItemState::Executed || r.state == ItemState::Failed {
                r.fights
            } else {
                0
            },
            at: self.m.now(),
            detail: json!({"title": r.title, "message": r.message, "preapproval": r.preapproval}),
        })?;
        Ok(())
    }

    fn done_today(&self, item: &str) -> bool {
        !self.options.force && self.today.executed.contains(item)
    }

    fn fights_today(&self, item: &str) -> u32 {
        if self.options.force {
            0
        } else {
            self.today.fights.get(item).copied().unwrap_or(0)
        }
    }

    /// Fights started today by the items under a key prefix (`<step>:<account>:`).
    fn fights_today_under(&self, prefix: &str) -> u32 {
        if self.options.force {
            return 0;
        }
        self.today
            .fights
            .range(prefix.to_owned()..)
            .take_while(|(k, _)| k.starts_with(prefix))
            .map(|(_, &n)| n)
            .sum()
    }

    /// The plan an item made earlier today that still waits for confirmation.
    fn pending_today(&self, item: &str) -> Option<String> {
        if self.options.dry_run || self.options.force {
            return None;
        }
        let id = self.today.pending.get(item)?;
        let plan = self.m.plan_by_id(id).ok()?;
        (plan.state == PlanState::Pending && self.m.now() <= plan.expires_at).then_some(plan.id)
    }

    /// Plans a request and runs it if a pre-approval covers it (unless dry or unattended
    /// without one); the item's report.
    async fn request(&self, mut r: ItemReport, request: Request) -> Result<ItemReport> {
        if !self.options.dry_run
            && !self.options.force
            && let Some(id) = self.today.pending.get(&r.item)
            && let Ok(plan) = self.m.plan_by_id(id)
            && plan.state == PlanState::Pending
            && self.m.now() <= plan.expires_at
        {
            r.state = ItemState::Pending;
            r.plan_id = Some(plan.id);
            r.preapproval = plan.preapproval;
            r.message = Some("planned earlier today, still waiting for confirmation".into());
            return Ok(r);
        }
        let preview = match self.m.preview(request.clone()).await {
            Ok(p) => p,
            Err(e) => {
                r.state = if refusal(&e) {
                    ItemState::Refused
                } else {
                    ItemState::Error
                };
                r.message = Some(e.to_string());
                self.record(&r)?;
                return Ok(r);
            }
        };
        r.title = preview.title.clone();
        r.preapproval = preview.preapproval.clone();
        r.fights = preview.cost.fights;
        if preview.calls.is_empty() {
            r.state = ItemState::Nothing;
            r.fights = 0;
            r.message = Some("already as wanted".into());
            self.record(&r)?;
            return Ok(r);
        }
        if self.options.dry_run {
            r.plan_id = Some(preview.id);
            r.state = if preview.preapproval.is_some() {
                ItemState::WouldRun
            } else {
                ItemState::NeedsApproval
            };
            return Ok(r);
        }
        if self.options.unattended && preview.preapproval.is_none() {
            r.state = ItemState::NeedsApproval;
            r.fights = 0;
            r.message = Some("no pre-approval covers it: not planned in an unattended run".into());
            self.record(&r)?;
            return Ok(r);
        }
        match self.m.submit(request).await {
            Ok(s) => {
                r.plan_id = Some(s.plan.id.clone());
                r.preapproval = s.plan.preapproval.clone();
                match s.outcome {
                    Some(o) => {
                        let ups = self.note_level_ups(&s.plan, &o);
                        self.loot
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner)
                            .extend(o.loot.iter().cloned());
                        self.unlocks
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner)
                            .extend(o.unlocks.iter().cloned());
                        r.fights = fights_started(&s.plan, &o);
                        r.state = if o.state == PlanState::Executed {
                            ItemState::Executed
                        } else {
                            ItemState::Failed
                        };
                        let failures: Vec<String> = o
                            .results
                            .iter()
                            .filter_map(|c| {
                                c.error
                                    .as_ref()
                                    .map(|e| format!("call {}: {e}", c.call + 1))
                            })
                            .collect();
                        let mut notes = Vec::new();
                        if !failures.is_empty() {
                            notes.push(if s.plan.cost.fights > 0 {
                                format!(
                                    "{} of {} fights started; {}",
                                    r.fights,
                                    s.plan.cost.fights,
                                    failures.join("; ")
                                )
                            } else {
                                failures.join("; ")
                            });
                        }
                        match &o.stopped {
                            Some(why) => notes.push(format!(
                                "{} of {} fights started; {why}",
                                r.fights, s.plan.cost.fights
                            )),
                            None if !ups.is_empty() => {
                                notes.push(format!("levelled up: {}", ups.join(", ")));
                            }
                            None => {}
                        }
                        if !notes.is_empty() {
                            r.message = Some(notes.join("; "));
                        }
                    }
                    None => {
                        r.fights = 0;
                        r.state = ItemState::Pending;
                        r.message = Some(format!(
                            "waiting for confirmation: lw plan confirm {}",
                            s.plan.id
                        ));
                    }
                }
            }
            Err(e) => {
                r.fights = 0;
                r.state = if refusal(&e) {
                    ItemState::Refused
                } else {
                    ItemState::Error
                };
                r.message = Some(e.to_string());
            }
        }
        self.record(&r)?;
        Ok(r)
    }

    /// Notes the level-ups a plan's fights reported (see `Manager::execute`); in words.
    fn note_level_ups(
        &self,
        plan: &crate::plan::Plan,
        outcome: &crate::plan::Outcome,
    ) -> Vec<String> {
        let account = plan.accounts.first().cloned().unwrap_or_default();
        let mut words = Vec::new();
        let mut leveled = self
            .leveled
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        for r in &outcome.results {
            for u in r
                .response
                .get("level_ups")
                .and_then(serde_json::Value::as_array)
                .into_iter()
                .flatten()
            {
                let num = |k: &str| u.get(k).and_then(serde_json::Value::as_u64);
                let (Some(leek), Some(from), Some(to)) = (num("leek"), num("from"), num("to"))
                else {
                    continue;
                };
                let name = u
                    .get("name")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default()
                    .to_owned();
                let (from, to) = (
                    u16::try_from(from).unwrap_or(0),
                    u16::try_from(to).unwrap_or(0),
                );
                words.push(format!("{name} {from} → {to}"));
                leveled
                    .entry((account.clone(), leek))
                    .and_modify(|e| e.2 = e.2.max(to))
                    .or_insert((name, from, to));
            }
        }
        words
    }

    /// Why a fighter's fights stop in this run: one of its leeks levelled up earlier.
    fn level_stop(&self, account: &str, target: &FightTarget) -> Option<String> {
        let leveled = self
            .leveled
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let ups: Vec<String> = leveled
            .iter()
            .filter(|((a, leek), _)| {
                a == account
                    && match target {
                        FightTarget::Solo { leek: l } => l == leek,
                        FightTarget::Farmer => true,
                        // The compositions' leeks are not known here.
                        FightTarget::Team { .. } => false,
                    }
            })
            .map(|(_, (name, from, to))| format!("{name} {from} → {to}"))
            .collect();
        (!ups.is_empty()).then(|| {
            format!(
                "{}: fights stopped (levelled up in this run)",
                ups.join(", ")
            )
        })
    }

    fn accounts(&self, step: &RoutineStep) -> Result<Vec<String>> {
        if step.accounts.is_empty() || step.accounts.iter().any(|a| a == "*") {
            return Ok(self.m.account_names());
        }
        step.accounts
            .iter()
            .map(|a| {
                self.m.account(a)?;
                Ok(a.to_lowercase())
            })
            .collect()
    }

    async fn step(&self, index: usize, step: &RoutineStep) -> StepReport {
        let mut report = StepReport {
            index,
            action: step.action.clone(),
            label: step_label(index, step),
            items: Vec::new(),
            error: None,
            distributions: Vec::new(),
        };
        let result = match step.action.as_str() {
            "garden.fight" => {
                self.garden(index, step, &mut report.items, &mut report.distributions)
                    .await
            }
            "garden.buy_fights" => self.buy_fights(index, step, &mut report.items).await,
            "garden.boss" => self.boss(index, step, &mut report.items).await,
            "loadout.optimize" => self.optimize(index, step, &mut report.items).await,
            "leek.capital" => self.capital(index, step, &mut report.items).await,
            "tournament.register" | "tournament.unregister" => {
                self.tournament(index, step, &mut report.items).await
            }
            "br.register" | "br.unregister" => self.br(index, step, &mut report.items).await,
            "ai.pull" => self.pull(index, step, &mut report.items).await,
            "fights.harvest" => self.harvest(index, step, &mut report.items).await,
            other => Err(Error::Config(format!("unknown action `{other}`"))),
        };
        if let Err(e) = result {
            report.error = Some(e.to_string());
        }
        report
    }

    /// The leeks of an account a step selects (by id or name), in id order.
    fn select_leeks(
        step: &RoutineStep,
        farmer: &leekwars_api::Farmer,
    ) -> Vec<leekwars_api::FarmerLeek> {
        let all = step.leeks.is_empty() || step.leeks.iter().any(|l| l == "*");
        let mut leeks: Vec<_> = farmer
            .leeks
            .values()
            .filter(|l| {
                all || step
                    .leeks
                    .iter()
                    .any(|s| *s == l.id.to_string() || s.eq_ignore_ascii_case(&l.name))
            })
            .cloned()
            .collect();
        leeks.sort_by_key(|l| l.id);
        leeks
    }

    async fn garden(
        &self,
        index: usize,
        step: &RoutineStep,
        items: &mut Vec<ItemReport>,
        distributions: &mut Vec<Distribution>,
    ) -> Result<()> {
        let target = step.target.as_deref().unwrap_or("solo");
        let behavior: Option<Behavior> = step
            .behavior
            .as_deref()
            .map(str::parse)
            .transpose()
            .map_err(Error::Config)?;
        let policy: OpponentPolicy = step
            .policy
            .as_deref()
            .map(str::parse)
            .transpose()
            .map_err(Error::Config)?
            .unwrap_or_default();
        let pacing: Pacing = step
            .pacing
            .as_deref()
            .map(str::parse)
            .transpose()
            .map_err(Error::Config)?
            .unwrap_or_default();
        let kind: &str = behavior.map_or(target, |b| b.as_str());
        let stop_on_level_up = step.stop_on_level_up.unwrap_or(true)
            && pacing == Pacing::Wait
            && policy != OpponentPolicy::Batch;
        let keep = step.keep.unwrap_or(0);
        let keep_for = step.keep_for.clone().unwrap_or_default();
        let reserved = keep_for.total();
        let team_keep = step.team_keep.unwrap_or(0);
        let fights = step.fights.unwrap_or(FightCount::All(All::All));
        let batch = |n: u32| {
            if policy == OpponentPolicy::Batch {
                n - n % 5
            } else {
                n
            }
        };
        // `weights` and `todo` names no leek of any account matched (typos).
        let mut unmatched: BTreeSet<&str> = step
            .weights
            .keys()
            .chain(step.todo.keys())
            .map(String::as_str)
            .filter(|k| *k != "farmer")
            .collect();
        let mut seen_compositions = BTreeSet::new();
        for account in self.accounts(step)? {
            let state = async {
                let client = self.m.reader(&account).await?;
                let farmer = client.farmer().await?;
                let garden = self.m.garden(&client).await?;
                // Level locks matter only to `equalize`; blocked experience is only in the
                // private leek data, read for the leeks below the maximum level.
                let mut locked = BTreeSet::new();
                if behavior == Some(Behavior::Equalize) {
                    for l in farmer.leeks.values() {
                        let blocked = if l.level >= MAX_LEVEL {
                            true
                        } else {
                            client
                                .leek_private(l.id, leekwars_api::CachePolicy::Refresh)
                                .await?
                                .other
                                .get("xp_blocked")
                                .and_then(serde_json::Value::as_bool)
                                .unwrap_or(false)
                        };
                        if blocked {
                            locked.insert(l.id);
                        }
                    }
                }
                Ok::<_, Error>((farmer, garden, locked))
            }
            .await;
            let (farmer, garden, locked) = match state {
                Ok(s) => s,
                Err(e) => {
                    let mut r = self.item(
                        format!("{index}:{account}"),
                        Some(&account),
                        format!("{kind} garden fights"),
                    );
                    r.state = ItemState::Error;
                    r.message = Some(e.to_string());
                    items.push(r);
                    continue;
                }
            };
            let left = u32::try_from(garden.fights.max(0)).unwrap_or(0);
            let mut pool = left.saturating_sub(keep).saturating_sub(reserved);
            let mut wanted: Vec<(String, String, FightTarget, u32)> = Vec::new();
            let mut dist = Distribution {
                account: account.clone(),
                behavior: kind.to_owned(),
                fights_left: left,
                keep,
                reserved: reserved.min(left.saturating_sub(keep)),
                shares: Vec::new(),
                note: None,
            };
            let mut notes: Vec<String> = Vec::new();
            if reserved > 0 {
                notes.push(format!(
                    "reserved: {}",
                    reserves_text(keep_for.br.unwrap_or(0), keep_for.boss.unwrap_or(0))
                ));
            }
            let solo_key = |id: u64| format!("{index}:{account}:solo:{id}");
            let farmer_key = format!("{index}:{account}:farmer");
            let leeks = Self::select_leeks(step, &farmer);
            for l in &leeks {
                unmatched.retain(|k| {
                    !names(
                        k,
                        &Fighter {
                            id: l.id,
                            name: l.name.clone(),
                            level: l.level,
                            locked: false,
                        },
                    )
                });
            }
            match (behavior, target) {
                (Some(b), _) => {
                    let mut fighters: Vec<Fighter> = leeks
                        .iter()
                        .map(|l| Fighter {
                            id: l.id,
                            name: l.name.clone(),
                            level: l.level,
                            locked: locked.contains(&l.id),
                        })
                        .collect();
                    if b == Behavior::Solo {
                        // The first leek of `leeks` this account has.
                        fighters = step
                            .leeks
                            .iter()
                            .find_map(|s| fighters.iter().find(|f| names(s, f)).cloned())
                            .into_iter()
                            .collect();
                        if fighters.is_empty() {
                            dist.note = Some("none of `leeks` is this account's".into());
                        }
                    }
                    let budget = match (b, fights) {
                        (Behavior::Todolist, _) | (_, FightCount::All(_)) => pool,
                        (_, FightCount::Count(n)) => n
                            .saturating_sub(self.fights_today_under(&format!("{index}:{account}:")))
                            .min(pool),
                    };
                    // A todolist counts what is still to do today.
                    let todo: BTreeMap<String, u32> = step
                        .todo
                        .iter()
                        .map(|(k, &n)| {
                            let key = if k == "farmer" {
                                farmer_key.clone()
                            } else {
                                fighters
                                    .iter()
                                    .find(|f| names(k, f))
                                    .map_or_else(String::new, |f| solo_key(f.id))
                            };
                            (k.clone(), n.saturating_sub(self.fights_today(&key)))
                        })
                        .collect();
                    let farmer_open = garden.farmer_enabled;
                    let alloc = distribute(b, budget, &fighters, farmer_open, &step.weights, &todo);
                    if dist.note.is_none() {
                        dist.note = alloc.note;
                    }
                    for (f, n) in fighters.iter().zip(alloc.leeks) {
                        if n > 0 || b != Behavior::Todolist || todo.keys().any(|k| names(k, f)) {
                            wanted.push((
                                solo_key(f.id),
                                format!("solo fights for {}", f.name),
                                FightTarget::Solo { leek: f.id },
                                n,
                            ));
                        }
                    }
                    let farmer_wanted = match b {
                        Behavior::Farmer => true,
                        Behavior::Todolist => step.todo.contains_key("farmer"),
                        Behavior::Balanced | Behavior::Equalize => farmer_open,
                        _ => false,
                    };
                    if farmer_wanted {
                        wanted.push((
                            farmer_key.clone(),
                            format!("farmer fights for {}", farmer.name),
                            FightTarget::Farmer,
                            alloc.farmer,
                        ));
                    }
                }
                (None, "solo") => {
                    let k = leeks.len() as u32;
                    let shares: Vec<u32> = match fights {
                        FightCount::All(_) => (0..k)
                            .map(|i| pool / k.max(1) + u32::from(i < pool % k.max(1)))
                            .collect(),
                        FightCount::Count(n) => leeks
                            .iter()
                            .map(|l| n.saturating_sub(self.fights_today(&solo_key(l.id))))
                            .collect(),
                    };
                    for (l, share) in leeks.iter().zip(shares) {
                        let n = share.min(pool);
                        pool -= n;
                        wanted.push((
                            solo_key(l.id),
                            format!("solo fights for {}", l.name),
                            FightTarget::Solo { leek: l.id },
                            n,
                        ));
                    }
                }
                (None, "farmer") => {
                    let n = match fights {
                        FightCount::All(_) => pool,
                        FightCount::Count(n) => {
                            n.saturating_sub(self.fights_today(&farmer_key)).min(pool)
                        }
                    };
                    wanted.push((
                        farmer_key.clone(),
                        format!("farmer fights for {}", farmer.name),
                        FightTarget::Farmer,
                        n,
                    ));
                }
                _ => {}
            }
            if target == "team" || step.team {
                for c in &garden.my_compositions {
                    if !seen_compositions.insert(c.id) {
                        continue;
                    }
                    let key = format!("{index}:team:{}", c.id);
                    let site_left = u32::try_from(c.fights.max(0)).unwrap_or(0);
                    let left = site_left.saturating_sub(team_keep);
                    let n = match (target, fights, step.team_share) {
                        ("team", FightCount::Count(n), _) => {
                            n.saturating_sub(self.fights_today(&key)).min(left)
                        }
                        (_, _, Some(share)) => {
                            // A share of the day's team fights: those left plus those this
                            // step started today.
                            let day = site_left + self.fights_today(&key);
                            notes.push(format!("team {}: {share} of {day}", c.name));
                            share
                                .of(day)
                                .saturating_sub(self.fights_today(&key))
                                .min(left)
                        }
                        _ => left,
                    };
                    wanted.push((
                        key,
                        format!("team fights for {}", c.name),
                        FightTarget::Team { composition: c.id },
                        n,
                    ));
                }
            }
            let level = |id: u64| leeks.iter().find(|l| l.id == id).map(|l| l.level);
            for (_, title, t, n) in &wanted {
                dist.shares.push(Share {
                    kind: t.kind().to_owned(),
                    name: title
                        .split_once(" for ")
                        .map_or_else(|| title.clone(), |(_, n)| n.to_owned()),
                    level: match t {
                        FightTarget::Solo { leek } => level(*leek),
                        _ => None,
                    },
                    fights: batch(*n),
                });
            }
            if !notes.is_empty() {
                dist.note = Some(match dist.note.take() {
                    Some(n) => format!("{n}; {}", notes.join("; ")),
                    None => notes.join("; "),
                });
            }
            distributions.push(dist);
            for (key, title, fight_target, n) in wanted {
                let mut r = self.item(key, Some(&account), title);
                let n = batch(n);
                if n > 0
                    && let Some(why) = self.level_stop(&account, &fight_target)
                {
                    r.message = Some(why);
                    items.push(r);
                    continue;
                }
                if n == 0 {
                    let done = self.fights_today(&r.item);
                    r.state = if done > 0 {
                        ItemState::Done
                    } else {
                        ItemState::Nothing
                    };
                    r.message = Some(if done > 0 {
                        format!("{done} fights started today")
                    } else {
                        "no fight to start".to_owned()
                    });
                    if r.state == ItemState::Nothing {
                        self.record(&r)?;
                    }
                    items.push(r);
                    continue;
                }
                let request = Request::GardenFight {
                    account: account.clone(),
                    target: fight_target,
                    count: n,
                    policy,
                    pacing,
                    stop_on_level_up,
                };
                items.push(self.request(r, request).await?);
            }
        }
        if !unmatched.is_empty() {
            return Err(Error::Config(format!(
                "`weights`/`todo` name no leek of the step's accounts: {}",
                unmatched.into_iter().collect::<Vec<_>>().join(", ")
            )));
        }
        Ok(())
    }

    async fn buy_fights(
        &self,
        index: usize,
        step: &RoutineStep,
        items: &mut Vec<ItemReport>,
    ) -> Result<()> {
        for account in self.accounts(step)? {
            let mut r = self.item(
                format!("{index}:{account}"),
                Some(&account),
                "buy the fight pack with habs".into(),
            );
            if self.done_today(&r.item) {
                r.state = ItemState::Done;
                items.push(r);
                continue;
            }
            let request = Request::GardenBuyFights {
                account: account.clone(),
            };
            items.push(self.request(r, request).await?);
        }
        Ok(())
    }

    async fn boss(
        &self,
        index: usize,
        step: &RoutineStep,
        items: &mut Vec<ItemReport>,
    ) -> Result<()> {
        let min_win = match step.min_win {
            Some(Portion::PerMille(p)) => p,
            _ => (DEFAULT_MIN_WIN * 1000.0).round() as u32,
        };
        let pacing: Pacing = step
            .pacing
            .as_deref()
            .map(str::parse)
            .transpose()
            .map_err(Error::Config)?
            .unwrap_or_default();
        let stop_on_level_up = step.stop_on_level_up.unwrap_or(true) && pacing == Pacing::Wait;
        let keep = step.keep.unwrap_or(0);
        for account in self.accounts(step)? {
            let key = format!("{index}:{account}:boss");
            let mut r = self.item(key.clone(), Some(&account), "boss fights".into());
            let done = self.fights_today(&key);
            let wanted = match step.fights {
                None => Some(1u32.saturating_sub(done)),
                Some(FightCount::Count(n)) => Some(n.saturating_sub(done)),
                Some(FightCount::All(_)) => None,
            };
            if wanted == Some(0) {
                r.state = ItemState::Done;
                r.message = Some(format!("{done} boss fights started today"));
                items.push(r);
                continue;
            }
            let exclude: Vec<u64> = self
                .leveled
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .keys()
                .filter(|(a, _)| *a == account)
                .map(|(_, l)| *l)
                .collect();
            let options = match self
                .m
                .boss_options_excluding(&account, &step.leeks, &step.bosses, &exclude)
                .await
            {
                Ok(o) => o,
                Err(e) => {
                    r.state = if refusal(&e) {
                        ItemState::Refused
                    } else {
                        ItemState::Error
                    };
                    r.message = Some(e.to_string());
                    self.record(&r)?;
                    items.push(r);
                    continue;
                }
            };
            let pool = options.fights_left.saturating_sub(keep);
            let n = wanted.map_or(pool, |w| w.min(pool));
            let threshold = f64::from(min_win) / 1000.0;
            let estimates = options
                .choices
                .iter()
                .map(choice_text)
                .collect::<Vec<_>>()
                .join("; ");
            let Some(best) = options
                .choices
                .iter()
                .find(|c| c.estimate.probability + 1e-9 >= threshold)
            else {
                r.message = Some(if options.choices.is_empty() {
                    "no boss or no leek to fight it".to_owned()
                } else {
                    format!("no boss reaches {:.0} % ({estimates})", threshold * 100.0)
                });
                self.record(&r)?;
                items.push(r);
                continue;
            };
            if n == 0 {
                r.message = Some(format!(
                    "no garden fight left for it ({} left, {keep} kept)",
                    options.fights_left
                ));
                self.record(&r)?;
                items.push(r);
                continue;
            }
            r.title = format!("boss fights: {}", choice_text(best));
            let request = Request::GardenBoss {
                account: account.clone(),
                boss: best.boss.id,
                participants: best.participants.iter().map(|l| l.id).collect(),
                count: n,
                min_win,
                pacing,
                stop_on_level_up,
            };
            let mut report = self.request(r, request).await?;
            if report.message.is_none() {
                report.message = Some(format!("estimates: {estimates}"));
            }
            items.push(report);
        }
        Ok(())
    }

    async fn optimize(
        &self,
        index: usize,
        step: &RoutineStep,
        items: &mut Vec<ItemReport>,
    ) -> Result<()> {
        let all = step.leeks.is_empty() || step.leeks.iter().any(|l| l == "*");
        for account in self.accounts(step)? {
            let flags: Vec<_> =
                self.m
                    .reopt_flags(Some(&account))?
                    .into_iter()
                    .filter(|f| {
                        all || step.leeks.iter().any(|k| {
                            *k == f.leek.to_string() || k.eq_ignore_ascii_case(&f.leek_name)
                        })
                    })
                    .collect();
            let by_leek = reopt::flagged(&flags);
            if by_leek.is_empty() {
                let mut r = self.item(
                    format!("{index}:{account}"),
                    Some(&account),
                    "re-optimise flagged leeks".into(),
                );
                r.message = Some("no leek flagged".into());
                items.push(r);
                continue;
            }
            for (leek, (name, reasons, examined)) in by_leek {
                let mut r = self.item(
                    format!("{index}:{account}:{leek}"),
                    Some(&account),
                    format!("re-optimise {name} ({})", reasons.join(", ")),
                );
                if self.m.optimizer().is_none() {
                    r.state = ItemState::Refused;
                    r.message = Some(PLANNER_MISSING.into());
                    self.record(&r)?;
                    items.push(r);
                    continue;
                }
                if examined && !self.options.force {
                    let note = flags
                        .iter()
                        .rev()
                        .find(|f| f.leek == leek)
                        .and_then(|f| f.note.clone())
                        .unwrap_or_default();
                    r.message = Some(format!(
                        "already {note} (the flag stays until a new level-up or item;                          `lw loadout optimize` runs it again)"
                    ));
                    items.push(r);
                    continue;
                }
                if let Some(pending) = self.pending_today(&r.item) {
                    r.state = ItemState::Pending;
                    r.plan_id = Some(pending);
                    r.message =
                        Some("planned earlier today, still waiting for confirmation".into());
                    items.push(r);
                    continue;
                }
                let answer = async {
                    let ctx = self
                        .m
                        .reopt_context(&account, leek, reasons.clone(), None)
                        .await?;
                    self.m.run_optimizer(ctx).await
                }
                .await;
                let answer = match answer {
                    Ok(a) => a,
                    Err(e) => {
                        r.state = if refusal(&e) {
                            ItemState::Refused
                        } else {
                            ItemState::Error
                        };
                        r.message = Some(e.to_string());
                        self.record(&r)?;
                        items.push(r);
                        continue;
                    }
                };
                match (answer.request(&account, leek), &answer.change) {
                    // Applying it clears the flags (`Manager::after_execution`).
                    (Some(request), _) => {
                        let mut report = self.request(r, request).await?;
                        let summary = answer.summary();
                        report.message = Some(match report.message.take() {
                            Some(m) => format!("{summary} · {m}"),
                            None => summary,
                        });
                        items.push(report);
                    }
                    (None, Some(ProposedChange::Manual { .. })) => {
                        r.state = ItemState::Refused;
                        r.message = Some(answer.summary());
                        self.record(&r)?;
                        items.push(r);
                    }
                    (None, _) => {
                        let note = format!("examined: {}", answer.summary());
                        if !self.options.dry_run {
                            self.m.note_reopt(&account, leek, &note)?;
                        }
                        r.message = Some(note);
                        self.record(&r)?;
                        items.push(r);
                    }
                }
            }
        }
        Ok(())
    }

    async fn capital(
        &self,
        index: usize,
        step: &RoutineStep,
        items: &mut Vec<ItemReport>,
    ) -> Result<()> {
        let stat = step
            .stat
            .clone()
            .ok_or_else(|| Error::Config("leek.capital: no `stat`".into()))?;
        for account in self.accounts(step)? {
            let farmer = match async {
                self.m
                    .reader(&account)
                    .await?
                    .farmer()
                    .await
                    .map_err(Error::from)
            }
            .await
            {
                Ok(f) => f,
                Err(e) => {
                    let mut r = self.item(
                        format!("{index}:{account}"),
                        Some(&account),
                        "spend unspent capital".into(),
                    );
                    r.state = ItemState::Error;
                    r.message = Some(e.to_string());
                    items.push(r);
                    continue;
                }
            };
            for leek in Self::select_leeks(step, &farmer) {
                let mut r = self.item(
                    format!("{index}:{account}:{}", leek.id),
                    Some(&account),
                    format!("spend {}'s capital on {stat}", leek.name),
                );
                if leek.capital == 0 {
                    r.message = Some("no unspent capital".into());
                    items.push(r);
                    continue;
                }
                let request = Request::LeekCapital {
                    account: account.clone(),
                    leek: leek.id,
                    stat: stat.clone(),
                    evidence: None,
                };
                items.push(self.request(r, request).await?);
            }
        }
        Ok(())
    }

    async fn tournament(
        &self,
        index: usize,
        step: &RoutineStep,
        items: &mut Vec<ItemReport>,
    ) -> Result<()> {
        let register = step.action == "tournament.register";
        let kinds: Vec<&str> = if step.entrants.is_empty() {
            vec!["leeks", "farmer", "teams"]
        } else {
            step.entrants.iter().map(String::as_str).collect()
        };
        let mut seen_compositions = BTreeSet::new();
        for account in self.accounts(step)? {
            let mut r = self.item(
                format!("{index}:{account}"),
                Some(&account),
                format!(
                    "{} tournaments",
                    if register {
                        "register to"
                    } else {
                        "unregister from"
                    }
                ),
            );
            if self.done_today(&r.item) {
                r.state = ItemState::Done;
                items.push(r);
                continue;
            }
            let state = async {
                let client = self.m.reader(&account).await?;
                let farmer = client.farmer().await?;
                let garden = self.m.garden(&client).await?;
                Ok::<_, Error>((farmer, garden))
            }
            .await;
            let (farmer, garden) = match state {
                Ok(s) => s,
                Err(e) => {
                    r.state = ItemState::Error;
                    r.message = Some(e.to_string());
                    items.push(r);
                    continue;
                }
            };
            let mut entrants = Vec::new();
            if kinds.contains(&"leeks") {
                entrants.extend(
                    Self::select_leeks(step, &farmer)
                        .iter()
                        .map(|l| Entrant::Leek { leek: l.id }),
                );
            }
            if kinds.contains(&"farmer") && (!register || farmer.leeks.len() >= 2) {
                entrants.push(Entrant::Farmer);
            }
            if kinds.contains(&"teams") {
                for c in &garden.my_compositions {
                    if seen_compositions.insert(c.id) {
                        entrants.push(Entrant::Team { composition: c.id });
                    }
                }
            }
            if entrants.is_empty() {
                r.message = Some("nothing to register".into());
                self.record(&r)?;
                items.push(r);
                continue;
            }
            let request = if register {
                Request::TournamentRegister {
                    account: account.clone(),
                    entrants,
                }
            } else {
                Request::TournamentUnregister {
                    account: account.clone(),
                    entrants,
                }
            };
            items.push(self.request(r, request).await?);
        }
        Ok(())
    }

    async fn br(
        &self,
        index: usize,
        step: &RoutineStep,
        items: &mut Vec<ItemReport>,
    ) -> Result<()> {
        let register = step.action == "br.register";
        for account in self.accounts(step)? {
            let mut r = self.item(
                format!("{index}:{account}"),
                Some(&account),
                format!(
                    "{} the battle royale",
                    if register {
                        "register to"
                    } else {
                        "unregister from"
                    }
                ),
            );
            if self.done_today(&r.item) {
                r.state = ItemState::Done;
                items.push(r);
                continue;
            }
            let farmer = match async {
                self.m
                    .reader(&account)
                    .await?
                    .farmer()
                    .await
                    .map_err(Error::from)
            }
            .await
            {
                Ok(f) => f,
                Err(e) => {
                    r.state = ItemState::Error;
                    r.message = Some(e.to_string());
                    items.push(r);
                    continue;
                }
            };
            let leeks: Vec<u64> = Self::select_leeks(step, &farmer)
                .iter()
                .filter(|l| !register || l.level >= BR_MIN_LEVEL)
                .map(|l| l.id)
                .collect();
            if leeks.is_empty() {
                r.message = Some(format!("no leek of level {BR_MIN_LEVEL} or more"));
                self.record(&r)?;
                items.push(r);
                continue;
            }
            let request = if register {
                Request::BrRegister {
                    account: account.clone(),
                    leeks,
                }
            } else {
                Request::BrUnregister {
                    account: account.clone(),
                    leeks,
                }
            };
            items.push(self.request(r, request).await?);
        }
        Ok(())
    }

    async fn pull(
        &self,
        index: usize,
        step: &RoutineStep,
        items: &mut Vec<ItemReport>,
    ) -> Result<()> {
        let folder = step
            .folder
            .clone()
            .or_else(|| self.m.config().workspace.ai_folder.clone())
            .ok_or_else(|| {
                Error::Config("ai.pull: no folder (set it or [workspace] ai_folder)".into())
            })?;
        let mut r = self.item(format!("{index}:ai.pull"), None, format!("pull `{folder}`"));
        if self.done_today(&r.item) {
            r.state = ItemState::Done;
            items.push(r);
            return Ok(());
        }
        let request = Request::AiPull {
            accounts: self.accounts(step)?,
            folder,
            rebase: step.rebase,
        };
        items.push(self.request(r, request).await?);
        Ok(())
    }

    async fn harvest(
        &self,
        index: usize,
        step: &RoutineStep,
        items: &mut Vec<ItemReport>,
    ) -> Result<()> {
        let mut r = self.item(format!("{index}:harvest"), None, "harvest fights".into());
        let accounts = self.accounts(step)?;
        match self
            .m
            .harvest(
                &accounts,
                None,
                step.limit.unwrap_or(usize::MAX),
                self.options.dry_run,
            )
            .await
        {
            Ok(h) => {
                r.state = ItemState::Harvested;
                r.message = Some(format!(
                    "{} missing, {} added, {} left for later, {} failed",
                    h.missing,
                    h.added,
                    h.left,
                    h.failed.len()
                ));
                self.record(&r)?;
                self.harvested
                    .fetch_add(h.added, std::sync::atomic::Ordering::Relaxed);
                items.push(r);
            }
            Err(e) => {
                r.state = if refusal(&e) {
                    ItemState::Refused
                } else {
                    ItemState::Error
                };
                r.message = Some(e.to_string());
                self.record(&r)?;
                items.push(r);
            }
        }
        Ok(())
    }
}

/// `nasu_samurai with A (L120), B (L99): 80 % (history: …)`.
fn choice_text(c: &BossChoice) -> String {
    format!(
        "{} with {}: {:.0} % ({}: {})",
        c.boss.name,
        c.participants
            .iter()
            .map(|l| format!("{} (L{})", l.name, l.level))
            .collect::<Vec<_>>()
            .join(", "),
        c.estimate.probability * 100.0,
        c.estimate.method,
        c.estimate.evidence
    )
}

impl Manager {
    /// Today in the `[daily] timezone` (`YYYY-MM-DD`).
    pub fn routine_day(&self) -> Result<String> {
        day_of(self.now(), &self.config().daily.timezone)
    }

    /// The routines of the config, with their problems and last runs.
    pub fn routines(&self) -> Result<Vec<RoutineInfo>> {
        let mut out = Vec::new();
        for r in &self.config().routines {
            let runs = self
                .store()
                .routine_runs(Some(&r.name), 5)?
                .into_iter()
                .filter_map(|row| run_summary(&row))
                .collect();
            out.push(RoutineInfo {
                name: r.name.clone(),
                description: r.description.clone(),
                steps: r
                    .steps
                    .iter()
                    .enumerate()
                    .map(|(i, s)| StepInfo {
                        index: i,
                        action: s.action.clone(),
                        label: step_label(i, s),
                        summary: step_summary(s),
                    })
                    .collect(),
                problems: check_routine(r),
                runs,
            });
        }
        Ok(out)
    }

    /// The last runs (every routine if `None`), newest first, as stored.
    pub fn routine_runs(&self, routine: Option<&str>, limit: u32) -> Result<Vec<RoutineReport>> {
        Ok(self
            .store()
            .routine_runs(routine, limit)?
            .into_iter()
            .filter_map(|row| RoutineReport::deserialize(&row.summary).ok())
            .collect())
    }

    /// Runs a routine of the config (see the [module](self) documentation). Refuses an
    /// unknown or invalid routine, and a routine already running.
    pub async fn run_routine(&self, name: &str, options: RunOptions) -> Result<RoutineReport> {
        let routine = self
            .config()
            .routine(name)
            .cloned()
            .ok_or_else(|| Error::Config(format!("no routine `{name}` in the config")))?;
        let problems = check_routine(&routine);
        if !problems.is_empty() {
            return Err(Error::Config(format!(
                "routine `{name}`: {}",
                problems.join("; ")
            )));
        }
        let options = RunOptions {
            dry_run: options.dry_run || self.is_read_only(),
            ..options
        };
        let started_at = self.now();
        let day = self.routine_day()?;
        if !options.dry_run
            && !self
                .store()
                .lock_routine(name, started_at, started_at - 3600)?
        {
            return Err(Error::Refused(format!(
                "routine `{name}` is already running"
            )));
        }
        let result = self.run_locked(&routine, &day, options, started_at).await;
        if !options.dry_run {
            self.store().unlock_routine(name)?;
        }
        result
    }

    async fn run_locked(
        &self,
        routine: &Routine,
        day: &str,
        options: RunOptions,
        started_at: i64,
    ) -> Result<RoutineReport> {
        let events = self.store().routine_events(&routine.name, day)?;
        let run = Run {
            m: self,
            routine: routine.name.clone(),
            day: day.to_owned(),
            options,
            today: Today::from_events(&events),
            harvested: std::sync::atomic::AtomicUsize::new(0),
            leveled: std::sync::Mutex::new(BTreeMap::new()),
            loot: std::sync::Mutex::new(Vec::new()),
            unlocks: std::sync::Mutex::new(Vec::new()),
        };
        let mut steps = Vec::new();
        for (i, step) in routine.steps.iter().enumerate() {
            steps.push(run.step(i, step).await);
        }
        let loot = run
            .loot
            .into_inner()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let unlocks = run
            .unlocks
            .into_inner()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let level_ups = run
            .leveled
            .into_inner()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .into_iter()
            .map(|((account, leek), (name, from, to))| LevelUp {
                account,
                leek,
                name,
                from,
                to,
            })
            .collect();
        let mut totals = RunTotals {
            harvested: run.harvested.into_inner(),
            ..RunTotals::default()
        };
        for s in &steps {
            if s.error.is_some() {
                totals.errors += 1;
            }
            for item in &s.items {
                totals.fights += item.fights;
                match item.state {
                    ItemState::Executed => totals.executed += 1,
                    ItemState::Failed => totals.failed += 1,
                    ItemState::Pending => totals.pending += 1,
                    ItemState::WouldRun => totals.would_run += 1,
                    ItemState::NeedsApproval => totals.needs_approval += 1,
                    ItemState::Nothing => totals.nothing += 1,
                    ItemState::Done => totals.done += 1,
                    ItemState::Refused => totals.refused += 1,
                    ItemState::Error => totals.errors += 1,
                    ItemState::Harvested => {}
                }
            }
        }
        let report = RoutineReport {
            routine: routine.name.clone(),
            day: day.to_owned(),
            dry_run: options.dry_run,
            unattended: options.unattended,
            started_at,
            finished_at: self.now(),
            steps,
            totals,
            level_ups,
            loot,
            unlocks,
        };
        if !options.dry_run {
            self.store().add_routine_run(&RoutineRunRow {
                seq: 0,
                routine: routine.name.clone(),
                day: day.to_owned(),
                started_at,
                finished_at: report.finished_at,
                summary: serde_json::to_value(&report).map_err(manager_store::StoreError::from)?,
            })?;
        }
        Ok(report)
    }
}

fn run_summary(row: &RoutineRunRow) -> Option<RunSummary> {
    let report = RoutineReport::deserialize(&row.summary).ok()?;
    Some(RunSummary {
        day: report.day,
        started_at: report.started_at,
        finished_at: report.finished_at,
        unattended: report.unattended,
        totals: report.totals,
    })
}

/// A systemd user service and timer running a routine every day.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TimerUnits {
    /// The service's file name (`lw-routine-<name>.service`).
    pub service_name: String,
    /// The timer's file name (`lw-routine-<name>.timer`).
    pub timer_name: String,
    /// The service unit.
    pub service: String,
    /// The timer unit.
    pub timer: String,
}

/// Quotes a word for a systemd command line or assignment (`%` is a specifier there).
fn systemd_quote(s: &str) -> String {
    let escaped = s
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('%', "%%");
    format!("\"{escaped}\"")
}

/// The systemd user units running `lw routine run <routine> --unattended` every day at
/// `at` (`HH:MM`, the machine's local time). `exe` is the `lw` binary; `home` the manager
/// home to pass as `LW_MANAGER_HOME`, if not the default. Nothing is enabled: the caller
/// writes the files and the user runs `systemctl --user enable --now <timer>`.
pub fn timer_units(routine: &str, at: &str, exe: &Path, home: Option<&Path>) -> Result<TimerUnits> {
    if routine.is_empty()
        || !routine
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return Err(Error::Config(format!(
            "routine name `{routine}`: use letters, digits, `-` and `_`"
        )));
    }
    let (h, m) = at
        .split_once(':')
        .and_then(|(h, m)| Some((h.parse::<u8>().ok()?, m.parse::<u8>().ok()?)))
        .filter(|&(h, m)| h < 24 && m < 60 && at.len() <= 5)
        .ok_or_else(|| Error::Config(format!("time `{at}`: use HH:MM (24-hour)")))?;
    let exe = exe
        .to_str()
        .ok_or_else(|| Error::Config("the lw binary's path is not UTF-8".into()))?;
    let unit = format!("lw-routine-{routine}");
    let environment = home
        .map(|h| {
            h.to_str()
                .map(|h| {
                    format!(
                        "Environment={}\n",
                        systemd_quote(&format!("LW_MANAGER_HOME={h}"))
                    )
                })
                .ok_or_else(|| Error::Config("the manager home's path is not UTF-8".into()))
        })
        .transpose()?
        .unwrap_or_default();
    let service = format!(
        "# Written by `lw routine install-timer`: runs the routine `{routine}` of leekwars-manager.\n\
         # Unattended: only plans a pre-approval covers run; the rest is reported, not planned.\n\
         [Unit]\n\
         Description=leekwars-manager routine {routine}\n\
         \n\
         [Service]\n\
         Type=oneshot\n\
         {environment}\
         ExecStart={} routine run {routine} --unattended\n",
        systemd_quote(exe)
    );
    let timer = format!(
        "# Written by `lw routine install-timer`.\n\
         [Unit]\n\
         Description=Run the leekwars-manager routine {routine} every day at {h:02}:{m:02}\n\
         \n\
         [Timer]\n\
         OnCalendar=*-*-* {h:02}:{m:02}:00\n\
         Persistent=true\n\
         RandomizedDelaySec=120\n\
         Unit={unit}.service\n\
         \n\
         [Install]\n\
         WantedBy=timers.target\n"
    );
    Ok(TimerUnits {
        service_name: format!("{unit}.service"),
        timer_name: format!("{unit}.timer"),
        service,
        timer,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn days_in_a_time_zone() {
        // 2027-01-01 23:30 UTC is already the 2nd in Paris.
        let t = 1_798_846_200;
        assert_eq!(day_of(t, "UTC").unwrap(), "2027-01-01");
        assert_eq!(day_of(t, "Europe/Paris").unwrap(), "2027-01-02");
        assert!(day_of(t, "Mars/Olympus").is_err());
        assert_eq!(day_start(t, "UTC").unwrap(), 1_798_761_600);
        assert_eq!(day_start(t, "Europe/Paris").unwrap(), 1_798_844_400);
    }

    #[test]
    fn checks_routines() {
        let ok = Routine {
            name: "daily".into(),
            description: None,
            steps: vec![
                RoutineStep {
                    action: "garden.fight".into(),
                    fights: Some(FightCount::Count(5)),
                    policy: Some("weakest".into()),
                    ..RoutineStep::default()
                },
                RoutineStep {
                    action: "tournament.register".into(),
                    entrants: vec!["leeks".into()],
                    ..RoutineStep::default()
                },
            ],
        };
        assert!(check_routine(&ok).is_empty(), "{:?}", check_routine(&ok));
        let bad = Routine {
            name: "da ily".into(),
            description: None,
            steps: vec![
                RoutineStep {
                    action: "garden.fight".into(),
                    target: Some("duo".into()),
                    policy: Some("best".into()),
                    entrants: vec!["leeks".into()],
                    ..RoutineStep::default()
                },
                RoutineStep {
                    action: "market.buy".into(),
                    ..RoutineStep::default()
                },
                RoutineStep {
                    action: "fights.harvest".into(),
                    leeks: vec!["x".into()],
                    ..RoutineStep::default()
                },
            ],
        };
        let problems = check_routine(&bad);
        assert_eq!(problems.len(), 6, "{problems:?}");
    }

    fn leek(id: u64, name: &str, level: u16) -> Fighter {
        Fighter {
            id,
            name: name.into(),
            level,
            locked: level >= MAX_LEVEL,
        }
    }

    #[test]
    fn equalize_leaves_level_locked_leeks_out() {
        let none = BTreeMap::new();
        // A max-level leek and a blocked one: only the free low leek catches up.
        let mut blocked = leek(3, "Blocked", 40);
        blocked.locked = true;
        let leeks = [leek(1, "Max", MAX_LEVEL), leek(2, "Low", 100), blocked];
        let eq = distribute(Behavior::Equalize, 30, &leeks, true, &none, &none);
        assert_eq!(eq.leeks, vec![0, 30, 0]);
        assert!(eq.note.as_deref().unwrap().contains("Blocked L40 (locked)"));
        // Every leek locked: balanced, farmer included.
        let all = [leek(1, "A", MAX_LEVEL), leek(2, "B", MAX_LEVEL)];
        let eq = distribute(Behavior::Equalize, 30, &all, true, &none, &none);
        assert_eq!(eq.leeks.iter().sum::<u32>() + eq.farmer, 30);
        assert!(eq.farmer > 0);
        assert!(eq.note.as_deref().unwrap().contains("level-locked"));
    }

    fn map(pairs: &[(&str, u32)]) -> BTreeMap<String, u32> {
        pairs.iter().map(|&(k, v)| (k.to_owned(), v)).collect()
    }

    #[test]
    fn splits_by_weight() {
        assert_eq!(split(10, &[2, 1, 1]), [5, 3, 2]);
        assert_eq!(split(10, &[1, 1, 1]), [4, 3, 3]);
        assert_eq!(split(3, &[0, 1]), [0, 3]);
        assert_eq!(split(5, &[0, 0]), [0, 0]);
        assert_eq!(split(0, &[1, 1]), [0, 0]);
        assert_eq!(split(1, &[1, 3]), [0, 1]);
    }

    #[test]
    fn behaviors_share_out_the_fights() {
        let leeks = [
            leek(1, "Alpha", 50),
            leek(2, "Beta", 40),
            leek(3, "Gamma", 45),
        ];
        let none = BTreeMap::new();
        let d = |b, budget, w: &BTreeMap<String, u32>, t: &BTreeMap<String, u32>| {
            distribute(b, budget, &leeks, true, w, t)
        };
        let solo = d(Behavior::Solo, 30, &none, &none);
        assert_eq!((solo.leeks, solo.farmer), (vec![30, 0, 0], 0));
        assert_eq!(d(Behavior::Farmer, 30, &none, &none).farmer, 30);
        let sb = d(Behavior::SoloBalanced, 30, &map(&[("beta", 2)]), &none);
        assert_eq!((sb.leeks, sb.farmer), (vec![8, 15, 7], 0));
        let b = d(
            Behavior::Balanced,
            40,
            &map(&[("farmer", 2), ("1", 2)]),
            &none,
        );
        assert_eq!((b.leeks, b.farmer), (vec![13, 7, 7], 13));
        // Without farmer fights, balanced leaves the farmer out.
        let closed = distribute(Behavior::Balanced, 30, &leeks, false, &none, &none);
        assert_eq!((closed.leeks, closed.farmer), (vec![10, 10, 10], 0));
        assert!(closed.note.is_some());
        // Equalize: the gaps to level 50 (Beta 10, Gamma 5).
        let eq = d(Behavior::Equalize, 30, &none, &none);
        assert_eq!((eq.leeks, eq.farmer), (vec![0, 20, 10], 0));
        let same = [leek(1, "A", 60), leek(2, "B", 60)];
        let eq = distribute(Behavior::Equalize, 30, &same, true, &none, &none);
        assert_eq!((eq.leeks, eq.farmer), (vec![10, 10], 10));
        // Todolist: in leek order then the farmer, within the budget.
        let todo = map(&[("farmer", 20), ("Alpha", 30), ("Gamma", 5)]);
        let t = d(Behavior::Todolist, 40, &none, &todo);
        assert_eq!((t.leeks, t.farmer), (vec![30, 0, 5], 5));
        assert!(t.note.unwrap().contains("55"));
        let t = d(Behavior::Todolist, 100, &none, &todo);
        assert_eq!((t.leeks, t.farmer, t.note), (vec![30, 0, 5], 20, None));
    }

    #[test]
    fn checks_behaviors() {
        let garden = |f: fn(&mut RoutineStep)| {
            let mut step = RoutineStep {
                action: "garden.fight".into(),
                ..RoutineStep::default()
            };
            f(&mut step);
            check_garden(&step)
        };
        assert!(
            garden(|s| {
                s.behavior = Some("balanced".into());
                s.weights = map(&[("farmer", 2)]);
                s.team = true;
                s.team_keep = Some(1);
                s.pacing = Some("fast".into());
                s.policy = Some("random".into());
            })
            .is_empty()
        );
        let one = |f: fn(&mut RoutineStep)| {
            let p = garden(f);
            assert_eq!(p.len(), 1, "{p:?}");
            p[0].clone()
        };
        assert!(one(|s| s.behavior = Some("lazy".into())).contains("unknown behavior"));
        assert!(
            one(|s| {
                s.behavior = Some("farmer".into());
                s.target = Some("solo".into());
            })
            .contains("not both")
        );
        assert!(one(|s| s.behavior = Some("todolist".into())).contains("needs `todo`"));
        assert!(
            one(|s| {
                s.behavior = Some("todolist".into());
                s.todo = map(&[("farmer", 1)]);
                s.fights = Some(FightCount::Count(3));
            })
            .contains("not `fights`")
        );
        assert!(one(|s| s.behavior = Some("solo".into())).contains("needs `leeks`"));
        assert!(
            one(|s| {
                s.behavior = Some("solo_balanced".into());
                s.weights = map(&[("farmer", 1)]);
            })
            .contains("farmer")
        );
        assert!(
            one(|s| {
                s.behavior = Some("farmer".into());
                s.weights = map(&[("x", 1)]);
            })
            .contains("`weights` does not apply")
        );
        assert!(one(|s| s.weights = map(&[("x", 1)])).contains("with a `behavior`"));
        assert!(one(|s| s.team_keep = Some(1)).contains("team_keep"));
        assert!(
            one(|s| {
                s.target = Some("team".into());
                s.team = true;
            })
            .contains("already starts them")
        );
        assert!(one(|s| s.pacing = Some("slow".into())).contains("unknown pacing"));
        assert!(
            one(|s| {
                s.pacing = Some("wait".into());
                s.policy = Some("batch".into());
            })
            .contains("batch")
        );
        // Options of other actions.
        let r = Routine {
            name: "x".into(),
            description: None,
            steps: vec![
                RoutineStep {
                    action: "leek.capital".into(),
                    ..RoutineStep::default()
                },
                RoutineStep {
                    action: "leek.capital".into(),
                    stat: Some("charisma".into()),
                    ..RoutineStep::default()
                },
                RoutineStep {
                    action: "garden.buy_fights".into(),
                    behavior: Some("farmer".into()),
                    leeks: vec!["x".into()],
                    ..RoutineStep::default()
                },
            ],
        };
        assert_eq!(check_routine(&r).len(), 4, "{:?}", check_routine(&r));
    }

    #[test]
    fn writes_timer_units() {
        let u = timer_units(
            "daily",
            "08:05",
            Path::new("/opt/my tools/lw"),
            Some(Path::new("/home/u/100%")),
        )
        .unwrap();
        assert_eq!(u.timer_name, "lw-routine-daily.timer");
        assert!(u.timer.contains("OnCalendar=*-*-* 08:05:00\n"));
        assert!(u.timer.contains("Persistent=true"));
        assert!(
            u.service
                .contains("ExecStart=\"/opt/my tools/lw\" routine run daily --unattended\n")
        );
        assert!(
            u.service
                .contains("Environment=\"LW_MANAGER_HOME=/home/u/100%%\"\n")
        );
        assert!(timer_units("daily", "24:00", Path::new("/lw"), None).is_err());
        assert!(timer_units("daily", "8h", Path::new("/lw"), None).is_err());
        assert!(timer_units("../x", "08:00", Path::new("/lw"), None).is_err());
        let plain = timer_units("d", "7:00", Path::new("/lw"), None).unwrap();
        assert!(!plain.service.contains("Environment"));
        assert!(plain.timer.contains("07:00:00"));
    }
}
