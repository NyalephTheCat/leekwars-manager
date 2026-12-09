//! Re-optimisation: leeks whose build should be optimised again (they levelled up, or the
//! account got an item or a craft they could use), and the planner that does it
//! (`loadout.optimize`, `lw loadout optimize`).
//!
//! The planner is the lab's per-leek re-optimisation (`lab-loadout::reoptimize`), installed
//! through [`LeekOptimizer`] ([`crate::ManagerBuilder::lab_optimizer`], feature `lab`; tests
//! install fakes). The manager gathers what it needs from the account ([`ReoptContext`]: the
//! leek, its account's other leeks and free stock, the fight types it plays with their
//! allies, the AI it runs, the `[optimize]` settings) and turns its answer into a normal plan:
//! `loadout.apply` (or `leek.capital` when only the unspent capital moves) carrying the
//! evidence (per fight type Elo ± interval, "validated") in its risks. The plan clears the
//! leek's flags when it executes; when nothing beats the worn build, the flags stay with a
//! note, and routines skip leeks whose every open flag carries one.

use std::collections::BTreeMap;
use std::fmt;
use std::path::PathBuf;
use std::sync::Arc;

use leekwars_api::CachePolicy;
use leekwars_data::GameData;
use manager_store::{OptimizeConfig, OptimizeTier, ReoptFlag};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::{Error, Result};
use crate::manager::{Manager, Submitted};
use crate::plan::Request;

/// One fight type the leek plays, with the other leeks of its side.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FightContext {
    /// `solo`, `farmer` or `team`.
    pub kind: String,
    /// Shown in reports (`solo`, `farmer`, `team <composition>`).
    pub name: String,
    /// The other leeks of its side, as the site gives them (`leek/get-private` for the
    /// account's leeks, `leek/get` for team mates of other farmers).
    pub allies: Vec<Value>,
    /// The leek's position in its side.
    pub slot: usize,
    /// Weight of the type in the choice.
    pub weight: f64,
}

/// The AI a leek runs: its files (paths as on the account), to pilot the fights.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AiCode {
    /// The entry file (`verdant/verdant.ls`).
    pub path: String,
    /// Every file of its folder, by path.
    pub files: BTreeMap<String, String>,
    /// LeekScript version.
    pub version: u8,
    /// Strict mode.
    pub strict: bool,
    /// Where the files were read (`account`, or the local tree).
    pub source: String,
}

/// What a planner gets to re-optimise one leek.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ReoptContext {
    /// Account.
    pub account: String,
    /// Leek id.
    pub leek: u64,
    /// Leek name.
    pub leek_name: String,
    /// Why (the open flags' reasons).
    pub reasons: Vec<String>,
    /// The leek as its owner sees it (`leek/get-private`).
    pub leek_private: Value,
    /// The account's inventory in lab-loadout's format (`{"habs", "crystals", "items"}`,
    /// free copies: potions included).
    pub inventory: Value,
    /// The account's other leeks as they are worn (`leek/get-private`).
    #[serde(default)]
    pub others: Vec<Value>,
    /// The fight types the leek plays (solo first).
    #[serde(default)]
    pub fights: Vec<FightContext>,
    /// The AI it runs, when it could be read.
    #[serde(default)]
    pub ai: Option<AiCode>,
    /// Highest tier of changes to propose.
    #[serde(default)]
    pub tier: OptimizeTier,
    /// The `[optimize]` settings (`suites_dir` resolved).
    #[serde(default)]
    pub settings: OptimizeConfig,
    /// The private corpus's root (relative suite draws start there), when known.
    #[serde(default)]
    pub private_root: Option<PathBuf>,
    /// Problems met while gathering (shown with the answer).
    #[serde(default)]
    pub notes: Vec<String>,
}

/// A change the planner proposes.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ProposedChange {
    /// A build to apply (`loadout.apply`).
    Build {
        /// Its name (shown in the plan).
        build_name: String,
        /// The build file's text (lab-loadout TOML or JSON, or an official loadout JSON).
        build: String,
    },
    /// Only the unspent capital, on one characteristic (`leek.capital`).
    Capital {
        /// The characteristic (`life`, `strength`…).
        stat: String,
    },
    /// Something no plan of the manager does by itself yet (purchases first, a forge plan).
    Manual {
        /// What to do.
        what: String,
    },
}

/// A proposal's result in one fight type.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TypeEvidence {
    /// The fight type (`solo`, `farmer`, `team`).
    pub kind: String,
    /// `screening` or `validation` (fresh seeds).
    pub phase: String,
    /// Elo gain against the worn build.
    pub elo: f64,
    /// Lower end of its 95 % interval.
    pub low: f64,
    /// Upper end.
    pub high: f64,
    /// Observations.
    pub pairs: u64,
    /// The sequential test's verdict, when it decided (`stronger`, `weaker`, `no difference`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verdict: Option<String>,
}

impl fmt::Display for TypeEvidence {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{}: {:+.0} Elo [{:+.0}, {:+.0}] over {} pairs ({}{})",
            self.kind,
            self.elo,
            self.low,
            self.high,
            self.pairs,
            self.phase,
            self.verdict
                .as_deref()
                .map(|v| format!(", {v}"))
                .unwrap_or_default()
        )
    }
}

/// Why the planner proposes what it proposes: the fights behind it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Evidence {
    /// The planner.
    pub planner: String,
    /// The proposal (`spend:life`, `spend:strength+items`, `restat:magic`…).
    pub proposal: String,
    /// Its tier (`spend`, `purchases`, `restat`, `forge`).
    pub tier: String,
    /// Its validation (fresh seeds) was stronger in some fight type and weaker in none.
    pub validated: bool,
    /// Its results by fight type (the validation's when there was one, else the screening's).
    pub results: Vec<TypeEvidence>,
    /// Fights played for the whole answer.
    pub fights: u64,
    /// Seconds it took.
    pub seconds: u64,
    /// Where the opponents came from, by fight type.
    pub pools: Vec<String>,
    /// Things to know (screening only, settings without opponents…).
    pub notes: Vec<String>,
}

/// One proposal the planner played (for reports).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ProposalLine {
    /// What it is.
    pub label: String,
    /// Its tier.
    pub tier: String,
    /// Weighted Elo gain of its latest results.
    pub score: f64,
    /// Whether it was validated.
    pub validated: bool,
}

/// The planner's answer for one leek.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Reoptimized {
    /// The change to make; `None` when nothing beats the worn build.
    pub change: Option<ProposedChange>,
    /// The fights behind the answer (the recommended proposal's, else the best one's).
    pub evidence: Evidence,
    /// Every proposal played, cheapest tier first then by score.
    #[serde(default)]
    pub proposals: Vec<ProposalLine>,
}

impl Reoptimized {
    /// The plan request of the change, if it is one the manager plans.
    pub fn request(&self, account: &str, leek: u64) -> Option<Request> {
        let evidence = Some(self.evidence.clone());
        match self.change.as_ref()? {
            ProposedChange::Build { build_name, build } => Some(Request::LoadoutApply {
                account: account.to_owned(),
                leek,
                build: build.clone(),
                build_name: build_name.clone(),
                evidence,
            }),
            ProposedChange::Capital { stat } => Some(Request::LeekCapital {
                account: account.to_owned(),
                leek,
                stat: stat.clone(),
                evidence,
            }),
            ProposedChange::Manual { .. } => None,
        }
    }

    /// One line: what was found.
    pub fn summary(&self) -> String {
        let e = &self.evidence;
        let results = e
            .results
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join("; ");
        let what = match &self.change {
            None if e.proposal.is_empty() => "no change beats the worn build".to_owned(),
            None => format!(
                "no change beats the worn build (best tried: {})",
                e.proposal
            ),
            Some(ProposedChange::Manual { what }) => format!("{} (by hand): {what}", e.proposal),
            Some(_) => format!(
                "{} ({})",
                e.proposal,
                if e.validated {
                    "validated"
                } else {
                    "not validated"
                }
            ),
        };
        let mut s = format!("{what}; {} fights in {} s", e.fights, e.seconds);
        if !results.is_empty() {
            s.push_str(&format!("; {results}"));
        }
        s
    }
}

/// Plugs a per-leek build planner (the lab's) into `loadout.optimize`.
pub trait LeekOptimizer: Send + Sync + fmt::Debug {
    /// Name shown in reports.
    fn name(&self) -> &str;
    /// The answer for one leek (`change: None` when the worn build stays the best), or why
    /// it could not tell. Runs fights: called off the async runtime.
    fn reoptimize(
        &self,
        ctx: &ReoptContext,
        game: &GameData,
    ) -> std::result::Result<Reoptimized, String>;
}

/// The message when no planner is installed.
pub const PLANNER_MISSING: &str = "no planner installed (lab-loadout's per-leek re-optimisation needs the `lab` feature): the flag is kept";

/// What `lw loadout optimize` (and the web's "optimise" button) did for one leek.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Optimization {
    /// Account.
    pub account: String,
    /// Leek id.
    pub leek: u64,
    /// Leek name.
    pub leek_name: String,
    /// The open flags' reasons (empty when the leek was not flagged).
    pub reasons: Vec<String>,
    /// The planner's answer.
    pub answer: Reoptimized,
    /// The plan made of it (a dry run when asked or read-only), if any.
    pub submitted: Option<Submitted>,
    /// What became of it, in words.
    pub message: String,
}

/// Leek ids and the reasons of their open flags (of one account).
pub(crate) fn flagged(flags: &[ReoptFlag]) -> BTreeMap<u64, (String, Vec<String>, bool)> {
    let mut by_leek: BTreeMap<u64, (String, Vec<String>, bool)> = BTreeMap::new();
    for f in flags {
        let e = by_leek
            .entry(f.leek)
            .or_insert_with(|| (f.leek_name.clone(), Vec::new(), true));
        e.1.push(f.reason.clone());
        // Examined already: every open flag carries a note.
        e.2 &= f.note.is_some();
    }
    by_leek
}

/// The private corpus's root: `$LEEKWARS_PRIVATE`, else two levels above the fight corpus.
fn private_root(m: &Manager) -> Option<PathBuf> {
    std::env::var_os("LEEKWARS_PRIVATE")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            let fights = m.config().workspace.fights_dir.as_ref()?;
            fights.parent()?.parent().map(PathBuf::from)
        })
}

fn local_ai(dir: &std::path::Path, folder: &str) -> Option<BTreeMap<String, String>> {
    fn walk(dir: &std::path::Path, prefix: &str, out: &mut BTreeMap<String, String>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for e in entries.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') {
                continue;
            }
            let rel = format!("{prefix}/{name}");
            let path = e.path();
            if path.is_dir() {
                walk(&path, &rel, out);
            } else if (name.ends_with(".ls") || name.ends_with(".leek"))
                && let Ok(text) = std::fs::read_to_string(&path)
            {
                out.insert(rel, text);
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(dir, folder, &mut out);
    (!out.is_empty()).then_some(out)
}

impl Manager {
    /// The open re-optimisation flags (of one account, or every account), oldest first.
    pub fn reopt_flags(&self, account: Option<&str>) -> Result<Vec<ReoptFlag>> {
        Ok(self.store().reopt_flags(account)?)
    }

    /// Clears a leek's open re-optimisation flags (its build was optimised again, or the
    /// user decided it is fine). Returns how many were open.
    pub fn clear_reopt(&self, account: &str, leek: u64) -> Result<usize> {
        self.ensure_writable("clearing a re-optimisation flag")?;
        Ok(self.store().clear_reopt(account, leek, self.now())?)
    }

    /// Notes on a leek's open flags what the last re-optimisation found (they stay open).
    pub(crate) fn note_reopt(&self, account: &str, leek: u64, note: &str) -> Result<()> {
        if !self.is_read_only() {
            self.store().note_reopt(account, leek, note)?;
        }
        Ok(())
    }

    /// Raises a re-optimisation flag (kept once per leek and reason; level-ups widen the
    /// open one). Returns whether something changed.
    pub(crate) fn flag_reopt(
        &self,
        account: &str,
        leek: u64,
        leek_name: &str,
        reason: String,
        levels: Option<(u16, u16)>,
    ) -> Result<bool> {
        if self.is_read_only() {
            return Ok(false);
        }
        Ok(self.store().flag_reopt(&ReoptFlag {
            seq: 0,
            account: account.to_owned(),
            leek,
            leek_name: leek_name.to_owned(),
            reason,
            from_level: levels.map(|l| l.0),
            to_level: levels.map(|l| l.1),
            at: self.now(),
            cleared_at: None,
            note: None,
        })?)
    }

    /// Everything the planner needs for one leek, read from the account: the leek, the
    /// other leeks, the free stock, the fight types it plays (solo; farmer when the account
    /// has several leeks and farmer fights; its team compositions), the AI it runs (the
    /// account's files, else the local `[workspace] ai_dir`), the settings.
    pub async fn reopt_context(
        &self,
        account: &str,
        leek: u64,
        reasons: Vec<String>,
        tier: Option<OptimizeTier>,
    ) -> Result<ReoptContext> {
        let client = self.reader(account).await?;
        let farmer = client.farmer().await?;
        let pl = client.leek_private(leek, CachePolicy::Bypass).await?;
        let mut notes = Vec::new();
        let mut ids: Vec<u64> = farmer.leeks.values().map(|l| l.id).collect();
        ids.sort_unstable();
        let mut others = Vec::new();
        for id in ids.iter().filter(|i| **i != leek) {
            others.push(
                client
                    .leek_private(*id, CachePolicy::Bypass)
                    .await?
                    .to_value(),
            );
        }
        let inventory = self.inventory(account, false).await?.to_lab_json();
        let garden = self.garden(&client).await.ok();
        let mut fights = vec![FightContext {
            kind: "solo".into(),
            name: "solo".into(),
            allies: Vec::new(),
            slot: 0,
            weight: 1.0,
        }];
        if ids.len() > 1 && garden.as_ref().is_none_or(|g| g.farmer_enabled) {
            fights.push(FightContext {
                kind: "farmer".into(),
                name: "farmer".into(),
                allies: others.clone(),
                slot: ids.iter().position(|i| *i == leek).unwrap_or(0),
                weight: 1.0,
            });
        }
        let team = farmer
            .other
            .get("team")
            .and_then(|t| t.get("id"))
            .and_then(Value::as_u64);
        if let Some(team) = team
            && garden.as_ref().is_none_or(|g| g.team_enabled)
        {
            match self.team_fights(&client, team, leek, &others).await {
                Ok(t) => fights.extend(t),
                Err(e) => notes.push(format!("team compositions not read ({e})")),
            }
        }
        let ai = match self.leek_ai_code(&client, &pl).await {
            Ok(ai) => ai,
            Err(e) => {
                notes.push(format!("the AI could not be read from the account ({e})"));
                None
            }
        };
        let ai = match ai {
            Some(ai) => Some(ai),
            None => {
                let local = self.local_ai_code(pl.ai_path());
                if local.is_some() {
                    notes.push("pilot: the local AI tree ([workspace] ai_dir)".into());
                }
                local
            }
        };
        let mut settings = self.config().optimize.clone();
        let private_root = private_root(self);
        if settings.suites_dir.is_none() {
            settings.suites_dir = private_root.as_ref().map(|r| r.join("suites"));
        }
        Ok(ReoptContext {
            account: account.to_owned(),
            leek,
            leek_name: pl.name.clone(),
            reasons,
            leek_private: pl.to_value(),
            inventory,
            others,
            fights,
            ai,
            tier: tier.unwrap_or_else(|| settings.tier()),
            settings,
            private_root,
            notes,
        })
    }

    /// The team compositions the leek fights in (`team/get/<id>`), with its team mates.
    async fn team_fights(
        &self,
        client: &leekwars_api::Client,
        team: u64,
        leek: u64,
        others: &[Value],
    ) -> Result<Vec<FightContext>> {
        let body: Value = client
            .get(&format!("team/get/{team}"), CachePolicy::Bypass)
            .await?;
        let mut out = Vec::new();
        let compositions = body
            .get("compositions")
            .and_then(Value::as_array)
            .into_iter()
            .flatten();
        for c in compositions {
            let members: Vec<u64> = c
                .get("leeks")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|l| l.get("id").and_then(Value::as_u64))
                .collect();
            let Some(slot) = members.iter().position(|m| *m == leek) else {
                continue;
            };
            let mut allies = Vec::new();
            for id in members.iter().filter(|m| **m != leek) {
                let own = others
                    .iter()
                    .find(|o| o.get("id").and_then(Value::as_u64) == Some(*id));
                allies.push(match own {
                    Some(o) => o.clone(),
                    None => {
                        client
                            .get::<Value>(&format!("leek/get/{id}"), CachePolicy::Bypass)
                            .await?
                    }
                });
            }
            out.push(FightContext {
                kind: "team".into(),
                name: format!(
                    "team {}",
                    c.get("name").and_then(Value::as_str).unwrap_or("?")
                ),
                allies,
                slot,
                weight: 1.0,
            });
        }
        Ok(out)
    }

    /// The AI the leek runs, read from the account: every file of its top folder.
    async fn leek_ai_code(
        &self,
        client: &leekwars_api::Client,
        pl: &leekwars_api::PrivateLeek,
    ) -> Result<Option<AiCode>> {
        let tree = client.ai_tree().await?;
        let Some(path) = tree
            .leek_ais
            .get(&pl.id.to_string())
            .cloned()
            .or_else(|| pl.ai_path().map(str::to_owned))
            .filter(|p| !p.is_empty())
        else {
            return Ok(None);
        };
        let Some(entry) = tree.files.iter().find(|f| f.path == path) else {
            return Ok(None);
        };
        let folder = path.split_once('/').map(|(f, _)| format!("{f}/"));
        let paths: Vec<String> = tree
            .files
            .iter()
            .filter(|f| folder.as_ref().is_none_or(|p| f.path.starts_with(p)))
            .map(|f| f.path.clone())
            .collect();
        let mut files = BTreeMap::new();
        for chunk in paths.chunks(50) {
            let mut pending: Vec<String> = chunk.to_vec();
            for _ in 0..10 {
                if pending.is_empty() {
                    break;
                }
                let refs: Vec<&str> = pending.iter().map(String::as_str).collect();
                let read = client.ai_read_many(&refs).await?;
                for f in read.files {
                    files.insert(f.path, f.code);
                }
                pending = read
                    .remaining
                    .iter()
                    .filter_map(|v| v.as_str().map(str::to_owned))
                    .collect();
            }
        }
        if !files.contains_key(&path) {
            return Ok(None);
        }
        Ok(Some(AiCode {
            version: u8::try_from(entry.version).unwrap_or(4).max(1),
            strict: entry
                .other
                .get("strict")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            path,
            files,
            source: "account".into(),
        }))
    }

    /// The AI from the local working tree (`[workspace] ai_dir`, deployed as `ai_folder`),
    /// when the leek's AI is in that folder.
    fn local_ai_code(&self, path: Option<&str>) -> Option<AiCode> {
        let w = &self.config().workspace;
        let (dir, folder, path) = (w.ai_dir.as_ref()?, w.ai_folder.as_ref()?, path?);
        let folder = super::folder_path(folder);
        if !path.starts_with(&format!("{folder}/")) {
            return None;
        }
        let files = local_ai(dir, &folder)?;
        files.contains_key(path).then(|| AiCode {
            path: path.to_owned(),
            files,
            version: 4,
            strict: false,
            source: format!("local tree {}", dir.display()),
        })
    }

    /// Runs the installed planner on a context (off the async runtime: it plays fights).
    pub async fn run_optimizer(&self, ctx: ReoptContext) -> Result<Reoptimized> {
        let optimizer = self
            .optimizer()
            .ok_or_else(|| Error::Refused(PLANNER_MISSING.into()))?;
        let game: Arc<GameData> = self.game_data().await?;
        let name = optimizer.name().to_owned();
        tokio::task::spawn_blocking(move || optimizer.reoptimize(&ctx, &game))
            .await
            .map_err(|e| Error::Refused(format!("planner `{name}` stopped: {e}")))?
            .map_err(|e| Error::Refused(format!("planner `{name}`: {e}")))
    }

    /// Re-optimises one leek now (flagged or not) and makes a plan of the answer: stored and
    /// pending (a pre-approval may run it) unless `dry_run` or read-only, when it is a dry
    /// run. Without an improvement the leek's open flags get a note (unless a dry run).
    pub async fn optimize_leek(
        &self,
        account: &str,
        leek: u64,
        tier: Option<OptimizeTier>,
        dry_run: bool,
    ) -> Result<Optimization> {
        if self.optimizer().is_none() {
            return Err(Error::Refused(PLANNER_MISSING.into()));
        }
        let reasons: Vec<String> = self
            .reopt_flags(Some(account))?
            .into_iter()
            .filter(|f| f.leek == leek)
            .map(|f| f.reason)
            .collect();
        let ctx = self
            .reopt_context(account, leek, reasons.clone(), tier)
            .await?;
        let leek_name = ctx.leek_name.clone();
        let answer = self.run_optimizer(ctx).await?;
        let dry = dry_run || self.is_read_only();
        let (submitted, message) = match (answer.request(account, leek), &answer.change) {
            (Some(request), _) => {
                let s = if dry {
                    Submitted {
                        plan: self.preview(request).await?,
                        outcome: None,
                    }
                } else {
                    self.submit(request).await?
                };
                let message = format!("{}: plan {}", answer.summary(), s.plan.id);
                (Some(s), message)
            }
            (None, Some(ProposedChange::Manual { .. })) => (None, answer.summary()),
            (None, _) => {
                let note = format!("examined: {}", answer.summary());
                if !dry && !reasons.is_empty() {
                    self.note_reopt(account, leek, &note)?;
                }
                (None, note)
            }
        };
        Ok(Optimization {
            account: account.to_owned(),
            leek,
            leek_name,
            reasons,
            answer,
            submitted,
            message,
        })
    }
}
