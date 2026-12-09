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
    All, FightCount, PlanState, Routine, RoutineEvent, RoutineRunRow, RoutineStep,
};
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::error::{Error, Result};
use crate::features::garden::{FightTarget, OpponentPolicy, fights_started};
use crate::features::tournament::{BR_MIN_LEVEL, Entrant};
use crate::manager::Manager;
use crate::plan::Request;

/// The actions a routine step can have.
pub const STEP_ACTIONS: [&str; 7] = [
    "garden.fight",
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

fn step_summary(step: &RoutineStep) -> String {
    let accounts = format!("accounts: {}", list(&step.accounts));
    match step.action.as_str() {
        "garden.fight" => {
            let fights = match step.fights {
                None | Some(FightCount::All(_)) => "all remaining fights".to_owned(),
                Some(FightCount::Count(n)) => format!("{n} fights"),
            };
            let target = step.target.as_deref().unwrap_or("solo");
            let per = match (target, step.fights) {
                ("solo", Some(FightCount::Count(_))) => " per leek",
                ("team", Some(FightCount::Count(_))) => " per composition",
                _ => "",
            };
            format!(
                "{target} · {fights}{per}{} · opponents: {} · {accounts}{}",
                step.keep
                    .map(|k| format!(" (keep {k})"))
                    .unwrap_or_default(),
                step.policy.as_deref().unwrap_or("weakest"),
                if target == "solo" {
                    format!(" · leeks: {}", list(&step.leeks))
                } else {
                    String::new()
                }
            )
        }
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
        let tournament = action.starts_with("tournament.");
        let mut not_for = |set: bool, option: &str| {
            if set {
                problems.push(format!("{at}: `{option}` does not apply"));
            }
        };
        not_for(!garden && step.target.is_some(), "target");
        not_for(!garden && step.fights.is_some(), "fights");
        not_for(!garden && step.keep.is_some(), "keep");
        not_for(!garden && step.policy.is_some(), "policy");
        not_for(!tournament && !step.entrants.is_empty(), "entrants");
        not_for(action != "ai.pull" && step.folder.is_some(), "folder");
        not_for(action != "ai.pull" && step.rebase, "rebase");
        not_for(action != "fights.harvest" && step.limit.is_some(), "limit");
        not_for(
            matches!(action, "ai.pull" | "fights.harvest") && !step.leeks.is_empty(),
            "leeks",
        );
        if garden {
            let target = step.target.as_deref().unwrap_or("solo");
            if !matches!(target, "solo" | "farmer" | "team") {
                problems.push(format!("{at}: target `{target}` (solo, farmer, team)"));
            }
            if target != "solo" && !step.leeks.is_empty() {
                problems.push(format!("{at}: `leeks` applies to solo fights only"));
            }
            if let Some(policy) = &step.policy
                && let Err(e) = policy.parse::<OpponentPolicy>()
            {
                problems.push(format!("{at}: {e}"));
            }
            if step.fights == Some(FightCount::Count(0)) {
                problems.push(format!("{at}: 0 fights"));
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
}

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
                        r.fights = fights_started(&s.plan, &o);
                        r.state = if o.state == PlanState::Executed {
                            ItemState::Executed
                        } else {
                            ItemState::Failed
                        };
                        if let Some(err) = o.results.iter().find_map(|c| c.error.clone()) {
                            r.message = Some(err);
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
        };
        let result = match step.action.as_str() {
            "garden.fight" => self.garden(index, step, &mut report.items).await,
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
    ) -> Result<()> {
        let target = step.target.as_deref().unwrap_or("solo");
        let policy: OpponentPolicy = step
            .policy
            .as_deref()
            .map(str::parse)
            .transpose()
            .map_err(Error::Config)?
            .unwrap_or_default();
        let keep = step.keep.unwrap_or(0);
        let fights = step.fights.unwrap_or(FightCount::All(All::All));
        let batch = |n: u32| {
            if policy == OpponentPolicy::Batch {
                n - n % 5
            } else {
                n
            }
        };
        let mut seen_compositions = BTreeSet::new();
        for account in self.accounts(step)? {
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
                    let mut r = self.item(
                        format!("{index}:{account}"),
                        Some(&account),
                        format!("{target} garden fights"),
                    );
                    r.state = ItemState::Error;
                    r.message = Some(e.to_string());
                    items.push(r);
                    continue;
                }
            };
            let mut pool = u32::try_from(garden.fights.max(0))
                .unwrap_or(0)
                .saturating_sub(keep);
            let mut wanted: Vec<(String, String, FightTarget, u32)> = Vec::new();
            match target {
                "solo" => {
                    let leeks = Self::select_leeks(step, &farmer);
                    let k = leeks.len() as u32;
                    let shares: Vec<u32> = match fights {
                        FightCount::All(_) => (0..k)
                            .map(|i| pool / k.max(1) + u32::from(i < pool % k.max(1)))
                            .collect(),
                        FightCount::Count(n) => leeks
                            .iter()
                            .map(|l| {
                                n.saturating_sub(
                                    self.fights_today(&format!("{index}:{account}:solo:{}", l.id)),
                                )
                            })
                            .collect(),
                    };
                    for (l, share) in leeks.iter().zip(shares) {
                        let n = share.min(pool);
                        pool -= n;
                        wanted.push((
                            format!("{index}:{account}:solo:{}", l.id),
                            format!("solo fights for {}", l.name),
                            FightTarget::Solo { leek: l.id },
                            n,
                        ));
                    }
                }
                "farmer" => {
                    let key = format!("{index}:{account}:farmer");
                    let n = match fights {
                        FightCount::All(_) => pool,
                        FightCount::Count(n) => n.saturating_sub(self.fights_today(&key)).min(pool),
                    };
                    wanted.push((
                        key,
                        format!("farmer fights for {}", farmer.name),
                        FightTarget::Farmer,
                        n,
                    ));
                }
                _ => {
                    for c in &garden.my_compositions {
                        if !seen_compositions.insert(c.id) {
                            continue;
                        }
                        let key = format!("{index}:team:{}", c.id);
                        let left = u32::try_from(c.fights.max(0)).unwrap_or(0);
                        let n = match fights {
                            FightCount::All(_) => left,
                            FightCount::Count(n) => {
                                n.saturating_sub(self.fights_today(&key)).min(left)
                            }
                        };
                        wanted.push((
                            key,
                            format!("team fights for {}", c.name),
                            FightTarget::Team { composition: c.id },
                            n,
                        ));
                    }
                }
            }
            for (key, title, fight_target, n) in wanted {
                let mut r = self.item(key, Some(&account), title);
                let n = batch(n);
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
        };
        let mut steps = Vec::new();
        for (i, step) in routine.steps.iter().enumerate() {
            steps.push(run.step(i, step).await);
        }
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
