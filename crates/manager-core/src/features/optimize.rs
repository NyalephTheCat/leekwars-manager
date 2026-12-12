//! The lab's per-leek re-optimisation as the manager's [`LeekOptimizer`] (feature `lab`):
//! `lab_loadout::reoptimize::reoptimize_leek` on the leek's worn build, its account's free
//! stock and other leeks, in the fight types it plays, piloted by the AI it runs.
//!
//! Opponents are the lab's pools near the leek's level: the suites of the lab's ledger (the
//! user-level PostgreSQL cluster, never started from here), else the suite files of the private
//! corpus resolved locally. Without any, the candidates are screened against the leek's own
//! build and the account's leeks only, never validated, and the answer says so. Fights run
//! locally (`[optimize] mode`, `threads`), cancelled after `timeout` seconds.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use lab_arena::suite::{Build, FightKind};
use lab_arena::{Mode, Suite, SuiteFile, Verdict};
use lab_loadout::avail::{Inventory, Prices, Source};
use lab_loadout::eval::{Evaluator, ai_from_source, default_settings};
use lab_loadout::reoptimize::{
    AccountState, FightSetting, LeekState, Proposal, ReoptimizeOptions, Tier, TypeResult,
    reoptimize_leek,
};
use lab_loadout::{Items, Loadout, import};
use leekwars_batch::Cancel;
use leekwars_data::{GameData, Stat};
use leekwars_engine::catalog::Catalog;
use manager_store::{EngineMode, OptimizeConfig, OptimizeTier, PoolSource};
use serde_json::Value;

use super::reopt::{
    Evidence, LeekOptimizer, ProposalLine, ProposedChange, ReoptContext, Reoptimized, TypeEvidence,
};

/// The planner's name in reports.
const NAME: &str = "lab-loadout reoptimize";

/// The fewest opponents a fight type should have before the level window is widened.
const MIN_OPPONENTS: usize = 8;

/// The lab's per-leek re-optimisation. Opponent pools are loaded once per source.
#[derive(Debug, Default)]
pub struct LabOptimizer {
    pools: Mutex<Option<(String, Arc<Pools>)>>,
}

/// Suites to draw opponents from.
#[derive(Debug, Default)]
struct Pools {
    /// Where they come from (`the lab's ledger`, `suite files in …`).
    source: String,
    suites: Vec<Suite>,
    /// Why a source was not used.
    problems: Vec<String>,
}

fn ledger_suites(settings: &OptimizeConfig) -> Result<Vec<Suite>, String> {
    let conn = match settings
        .ledger
        .clone()
        .or_else(|| std::env::var("LEEKWARS_LAB_DB").ok())
        .filter(|c| !c.is_empty())
    {
        Some(c) => c,
        None => lab_ledger::cluster::Cluster::user()
            .map_err(|e| e.to_string())?
            .conn_string(lab_ledger::cluster::DATABASE),
    };
    let mut ledger = lab_ledger::Ledger::connect(&conn).map_err(|e| e.to_string())?;
    let mut seen = std::collections::BTreeSet::new();
    let mut out = Vec::new();
    // Newest first: the latest version of each name.
    for r in ledger.suites().map_err(|e| e.to_string())? {
        if seen.insert(r.name.clone())
            && let Ok(s) = Suite::from_json(&r.content)
        {
            out.push(s);
        }
    }
    Ok(out)
}

fn file_suites(dir: &Path, root: Option<&Path>) -> Result<Vec<Suite>, String> {
    let mut paths: Vec<PathBuf> = std::fs::read_dir(dir)
        .map_err(|e| format!("{}: {e}", dir.display()))?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "toml"))
        .collect();
    paths.sort();
    let mut out = Vec::new();
    for p in paths {
        // A suite whose draw cannot be resolved here is skipped.
        if let Ok(s) = SuiteFile::read(&p).and_then(|f| f.resolve(root)) {
            out.push(s);
        }
    }
    Ok(out)
}

fn load_pools(settings: &OptimizeConfig, root: Option<&Path>) -> Pools {
    let mut problems = Vec::new();
    if matches!(settings.pools, PoolSource::Auto | PoolSource::Ledger) {
        match ledger_suites(settings) {
            Ok(s) if !s.is_empty() => {
                return Pools {
                    source: format!("the lab's ledger ({} suites)", s.len()),
                    suites: s,
                    problems,
                };
            }
            Ok(_) => problems.push("the lab's ledger has no suite".into()),
            Err(e) => problems.push(format!("the lab's ledger is not reachable ({e})")),
        }
    }
    if matches!(settings.pools, PoolSource::Auto | PoolSource::Corpus) {
        match &settings.suites_dir {
            Some(dir) => match file_suites(dir, root) {
                Ok(s) if !s.is_empty() => {
                    return Pools {
                        source: format!("{} suite files in {}", s.len(), dir.display()),
                        suites: s,
                        problems,
                    };
                }
                Ok(_) => problems.push(format!("no usable suite file in {}", dir.display())),
                Err(e) => problems.push(format!("no suite files ({e})")),
            },
            None => problems.push(
                "no suite directory ([optimize] suites_dir, $LEEKWARS_PRIVATE or [workspace] fights_dir)"
                    .into(),
            ),
        }
    }
    if settings.pools == PoolSource::None {
        problems.push("opponent pools are off ([optimize] pools = \"none\")".into());
    }
    Pools {
        source: String::new(),
        suites: Vec::new(),
        problems,
    }
}

fn kind_of(name: &str) -> FightKind {
    match name {
        "farmer" => FightKind::Farmer,
        "team" => FightKind::Team,
        _ => FightKind::Solo,
    }
}

fn same(a: &Build, b: &Build) -> bool {
    Build {
        name: String::new(),
        ..a.clone()
    } == Build {
        name: String::new(),
        ..b.clone()
    }
}

/// Indices of `levels` nearest `level`: within `gap`, the window doubled until there are
/// enough, nearest first, at most `max`.
fn nearest(levels: &[f64], level: f64, gap: f64, max: usize) -> Vec<usize> {
    let want = MIN_OPPONENTS.min(max).min(levels.len());
    let mut gap = gap.max(1.0);
    loop {
        let mut within: Vec<(f64, usize)> = levels
            .iter()
            .enumerate()
            .map(|(i, l)| ((l - level).abs(), i))
            .filter(|(d, _)| *d <= gap)
            .collect();
        if within.len() >= want || gap > 600.0 {
            within.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
            return within.into_iter().take(max).map(|(_, i)| i).collect();
        }
        gap *= 2.0;
    }
}

impl Pools {
    fn of(&self, kind: FightKind) -> impl Iterator<Item = &Suite> {
        self.suites.iter().filter(move |s| s.fight_type == kind)
    }

    /// Solo opponents near `level`.
    fn solo(&self, level: i32, gap: u32, max: usize) -> Vec<Vec<Build>> {
        let mut pool: Vec<Build> = Vec::new();
        for b in self.of(FightKind::Solo).flat_map(|s| &s.builds) {
            if !pool.iter().any(|p| same(p, b)) {
                pool.push(b.clone());
            }
        }
        let levels: Vec<f64> = pool.iter().map(|b| f64::from(b.level)).collect();
        nearest(&levels, f64::from(level), f64::from(gap), max)
            .into_iter()
            .map(|i| vec![pool[i].clone()])
            .collect()
    }

    /// Opponent sides near our side's levels: real compositions of the suites of `kind`,
    /// else sides made of near-level builds (`true`: synthetic).
    fn sides(
        &self,
        kind: FightKind,
        ours: &[i32],
        gap: u32,
        max: usize,
    ) -> (Vec<Vec<Build>>, bool) {
        let mean = |levels: &[i32]| {
            levels.iter().map(|l| f64::from(*l)).sum::<f64>() / levels.len().max(1) as f64
        };
        let mut comps: Vec<Vec<Build>> = Vec::new();
        for s in self.of(kind) {
            for c in &s.compositions {
                let side: Vec<Build> = c.iter().filter_map(|&i| s.builds.get(i).cloned()).collect();
                let dup = comps
                    .iter()
                    .any(|o| o.len() == side.len() && o.iter().zip(&side).all(|(a, b)| same(a, b)));
                if !side.is_empty() && !dup {
                    comps.push(side);
                }
            }
        }
        let target = mean(ours);
        if !comps.is_empty() {
            let levels: Vec<f64> = comps
                .iter()
                .map(|c| mean(&c.iter().map(|b| b.level).collect::<Vec<_>>()))
                .collect();
            let picked = nearest(&levels, target, f64::from(gap), max);
            return (
                picked.into_iter().map(|i| comps[i].clone()).collect(),
                false,
            );
        }
        // No real composition: one near-level build per slot, rotated.
        let mut pool: Vec<Build> = Vec::new();
        for b in self
            .of(kind)
            .chain(self.of(FightKind::Solo))
            .flat_map(|s| &s.builds)
        {
            if !pool.iter().any(|p| same(p, b)) {
                pool.push(b.clone());
            }
        }
        if pool.is_empty() {
            return (Vec::new(), true);
        }
        let levels: Vec<f64> = pool.iter().map(|b| f64::from(b.level)).collect();
        let near: Vec<Vec<usize>> = ours
            .iter()
            .map(|l| nearest(&levels, f64::from(*l), f64::from(gap), max.max(1)))
            .collect();
        let sides = (0..max)
            .map(|k| {
                near.iter()
                    .enumerate()
                    .map(|(j, n)| pool[n[(k + j) % n.len()]].clone())
                    .collect()
            })
            .collect();
        (sides, true)
    }
}

/// A leek as the arena's build, its characteristics as the site gives them (`total_*`).
fn build_of(v: &Value, items: &Items, label: &str) -> Result<Build, String> {
    let imported = import::from_leek(v, items, label).map_err(|e| e.to_string())?;
    let mut b = imported.loadout.to_build(items);
    let r = imported.real;
    b.life = r[Stat::Life];
    b.tp = r[Stat::Tp];
    b.mp = r[Stat::Mp];
    b.strength = r[Stat::Strength];
    b.wisdom = r[Stat::Wisdom];
    b.agility = r[Stat::Agility];
    b.resistance = r[Stat::Resistance];
    b.science = r[Stat::Science];
    b.magic = r[Stat::Magic];
    b.frequency = r[Stat::Frequency];
    b.cores = r[Stat::Cores];
    b.ram = r[Stat::Ram];
    Ok(b)
}

fn verdict(v: Verdict) -> String {
    match v {
        Verdict::AStronger => "stronger".into(),
        Verdict::BStronger => "weaker".into(),
        Verdict::NoDifference => "no difference".into(),
        Verdict::Identical => "identical".into(),
    }
}

fn evidence_of(results: &[TypeResult], phase: &str) -> Vec<TypeEvidence> {
    results
        .iter()
        .map(|r| TypeEvidence {
            kind: r.kind.name().to_owned(),
            phase: phase.to_owned(),
            elo: r.gain.elo,
            low: r.gain.elo_low,
            high: r.gain.elo_high,
            pairs: r.gain.pairs,
            verdict: r.verdict.map(verdict),
        })
        .collect()
}

fn tier_name(t: Tier) -> &'static str {
    match t {
        Tier::Spend => "spend",
        Tier::Purchases => "purchases",
        Tier::Restat => "restat",
        Tier::Forge => "forge",
    }
}

/// The plan to make of a proposal: only the unspent capital on one characteristic, a build,
/// or something to do by hand (purchases first, a forge plan).
fn change_of(p: &Proposal, worn: &Loadout, leek: &str) -> ProposedChange {
    let c = &p.candidate;
    match c.tier {
        Tier::Purchases => {
            let steps: Vec<String> = c
                .steps
                .iter()
                .filter(|s| !matches!(s.source, Source::Owned))
                .map(|s| format!("{} × {}", s.quantity, s.name))
                .collect();
            return ProposedChange::Manual {
                what: format!(
                    "get {} ({} habs, {} crystals), then apply the build",
                    steps.join(", "),
                    c.habs,
                    c.crystals
                ),
            };
        }
        Tier::Forge => {
            return ProposedChange::Manual {
                what: format!(
                    "{} alteration attempts at the forge (expected {} habs): `lw forge`",
                    c.forge.as_ref().map_or(0, |f| f.attempts.len()),
                    c.habs
                ),
            };
        }
        Tier::Spend | Tier::Restat => {}
    }
    let l = &c.loadout;
    let same_items =
        l.weapons == worn.weapons && l.chips == worn.chips && l.components == worn.components;
    let mut raised = Vec::new();
    let mut lowered = false;
    for s in Stat::ALL {
        let (a, b) = (
            worn.capital.get(&s).copied().unwrap_or(0),
            l.capital.get(&s).copied().unwrap_or(0),
        );
        if b > a {
            raised.push(s);
        }
        lowered |= b < a;
    }
    if same_items && !c.restat && !lowered && raised.len() == 1 {
        return ProposedChange::Capital {
            stat: raised[0].api_name().to_owned(),
        };
    }
    let mut build = l.clone();
    build.name = format!("{leek} {} L{}", c.label, l.level);
    ProposedChange::Build {
        build_name: build.name.clone(),
        build: build.to_toml(),
    }
}

impl LabOptimizer {
    /// A planner with no pool loaded yet.
    pub fn new() -> Self {
        Self::default()
    }

    fn pools(&self, settings: &OptimizeConfig, root: Option<&Path>) -> Arc<Pools> {
        let key = format!(
            "{:?}|{:?}|{:?}|{:?}",
            settings.pools, settings.ledger, settings.suites_dir, root
        );
        let mut cache = self.pools.lock().unwrap_or_else(|p| p.into_inner());
        if let Some((k, p)) = cache.as_ref()
            && *k == key
        {
            return Arc::clone(p);
        }
        // A thread of its own: the ledger's client runs its own runtime.
        let pools = std::thread::scope(|s| {
            s.spawn(|| load_pools(settings, root))
                .join()
                .unwrap_or_default()
        });
        let pools = Arc::new(pools);
        // Only a found pool is kept: a ledger started later is picked up.
        if !pools.suites.is_empty() {
            *cache = Some((key, Arc::clone(&pools)));
        }
        pools
    }
}

fn mode(m: EngineMode) -> Mode {
    match m {
        EngineMode::Interpreter => Mode::Interpreter,
        EngineMode::Jit => Mode::Jit,
        EngineMode::Plugin => {
            let base = std::env::var_os("XDG_CACHE_HOME")
                .filter(|v| !v.is_empty())
                .map(PathBuf::from)
                .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".cache")))
                .unwrap_or_else(std::env::temp_dir);
            Mode::Plugin {
                cache: base.join("leekwars/lab/plugins"),
            }
        }
    }
}

impl LeekOptimizer for LabOptimizer {
    fn name(&self) -> &str {
        NAME
    }

    fn reoptimize(&self, ctx: &ReoptContext, game: &GameData) -> Result<Reoptimized, String> {
        let started = Instant::now();
        let set = &ctx.settings;
        let items = Items::new(game.clone());
        let catalog = Catalog::new(game);
        let label = format!("leek {}", ctx.leek);
        let worn = import::from_leek(&ctx.leek_private, &items, &label)
            .map_err(|e| format!("the worn build: {e}"))?
            .loadout;
        let level = i32::from(worn.level);
        let mut notes = ctx.notes.clone();
        let others: Vec<Loadout> = ctx
            .others
            .iter()
            .filter_map(|o| {
                import::from_leek(o, &items, "other leek")
                    .map(|i| i.loadout)
                    .ok()
            })
            .collect();
        let inventory: Inventory = serde_json::from_value(ctx.inventory.clone())
            .map_err(|e| format!("the inventory: {e}"))?;
        let buy = ctx.tier >= OptimizeTier::Purchases;
        let account = AccountState {
            inventory,
            others,
            prices: Prices {
                buy,
                craft: buy,
                ..Prices::default()
            },
        };
        let base = worn.without_dead_components(&items).to_build(&items);
        let pools = self.pools(set, ctx.private_root.as_deref());
        let gap = set.level_gap;
        let max = set.max_opponents.max(1);
        let mut described = Vec::new();
        let mut settings = Vec::new();
        for f in &ctx.fights {
            let kind = kind_of(&f.kind);
            let allies: Vec<Build> = f
                .allies
                .iter()
                .filter_map(|a| build_of(a, &items, "ally").ok())
                .collect();
            let opponents = if kind == FightKind::Solo {
                pools.solo(level, gap, max)
            } else {
                let mut ours: Vec<i32> = allies.iter().map(|b| b.level).collect();
                ours.push(level);
                let (sides, synthetic) = pools.sides(kind, &ours, gap, max);
                if synthetic && !sides.is_empty() {
                    notes.push(format!(
                        "{}: no real composition in the pools, sides made of near-level builds",
                        f.name
                    ));
                }
                sides
            };
            if !opponents.is_empty() {
                let levels = opponents.iter().flatten().map(|b| b.level);
                let (lo, hi) = levels.fold((i32::MAX, i32::MIN), |(a, b), l| (a.min(l), b.max(l)));
                described.push(format!(
                    "{}: {} {} of levels {lo}–{hi} from {}",
                    f.name,
                    opponents.len(),
                    if kind == FightKind::Solo {
                        "builds"
                    } else {
                        "sides"
                    },
                    pools.source
                ));
            }
            settings.push(FightSetting {
                kind,
                opponents,
                allies,
                slot: f.slot,
                weight: f.weight,
            });
        }
        let mut validation_pairs = set.validation_pairs;
        if settings.iter().all(|s| s.opponents.is_empty()) {
            // Screening only, against the account's own builds.
            let mut own = vec![vec![base.clone()]];
            for o in &ctx.others {
                if let Ok(b) = build_of(o, &items, "own leek")
                    && (b.level - level).unsigned_abs() <= gap.max(1) * 4
                {
                    own.push(vec![b]);
                }
            }
            for s in &mut settings {
                s.opponents = if s.kind == FightKind::Solo {
                    own.clone()
                } else {
                    let mut side = s.allies.clone();
                    side.insert(s.slot.min(side.len()), base.clone());
                    vec![side]
                };
            }
            validation_pairs = 0;
            described.push(format!(
                "the leek's own build and {} of the account's leeks (no pool)",
                own.len() - 1
            ));
            notes.push(format!(
                "no opponent pool near level {level} ({}): screened against its own build and the account's leeks only, not validated",
                pools.problems.join("; ")
            ));
        }
        let ai = ctx.ai.as_ref().ok_or_else(|| {
            format!(
                "the leek's AI could not be read (on the account, or in [workspace] ai_dir){}",
                if ctx.notes.is_empty() {
                    String::new()
                } else {
                    format!(": {}", ctx.notes.join("; "))
                }
            )
        })?;
        let pilot = ai_from_source(&ai.path, ai.files.clone(), &ai.path, ai.version, ai.strict)
            .map_err(|e| format!("the pilot AI: {e}"))?;
        let cancel = Cancel::new();
        let mut eval = Evaluator::new(
            &catalog,
            pilot,
            &mode(set.mode),
            set.threads,
            &default_settings(),
            cancel.clone(),
        )
        .map_err(|e| e.to_string())?;
        let options = ReoptimizeOptions {
            purchases: buy,
            habs_cap: set.habs_cap,
            restat: ctx.tier >= OptimizeTier::Restat,
            forge: ctx.tier >= OptimizeTier::Forge,
            screening_pairs: set.screening_pairs.max(2),
            validation_pairs,
            seed: 23u64.wrapping_add(ctx.leek),
            ..ReoptimizeOptions::default()
        };
        let leek = LeekState {
            name: ctx.leek_name.clone(),
            loadout: worn.clone(),
        };
        let timeout = Duration::from_secs(set.timeout.max(1));
        let (done, wait) = std::sync::mpsc::channel::<()>();
        let watchdog = {
            let cancel = cancel.clone();
            std::thread::spawn(move || {
                if let Err(std::sync::mpsc::RecvTimeoutError::Timeout) = wait.recv_timeout(timeout)
                {
                    cancel.cancel();
                }
            })
        };
        let result = reoptimize_leek(&mut eval, &items, &leek, &account, &settings, &options);
        drop(done);
        let _ = watchdog.join();
        let r = result
            .map_err(|e| e.to_string())?
            .ok_or_else(|| {
                format!(
                    "stopped after the {} s timeout ({} fights played): raise [optimize] timeout or lower screening_pairs",
                    timeout.as_secs(),
                    eval.fights()
                )
            })?;
        notes.extend(r.notes.iter().cloned());
        if set.validation_pairs == 0 {
            notes.push("[optimize] validation_pairs = 0: screening only, not validated".into());
        }
        // The recommended proposal, else the one validation rejected, else the best screened.
        let shown = r
            .recommended
            .or_else(|| r.proposals.iter().position(|p| !p.validation.is_empty()))
            .or_else(|| {
                r.proposals
                    .iter()
                    .enumerate()
                    .max_by(|a, b| a.1.score.total_cmp(&b.1.score))
                    .map(|(i, _)| i)
            });
        let mut evidence = Evidence {
            planner: NAME.into(),
            fights: r.fights,
            seconds: started.elapsed().as_secs(),
            pools: described,
            notes,
            ..Evidence::default()
        };
        if let Some(p) = shown.map(|i| &r.proposals[i]) {
            evidence.proposal = p.candidate.label.clone();
            evidence.tier = tier_name(p.candidate.tier).into();
            evidence.validated = p.validated;
            evidence.results = if p.validation.is_empty() {
                evidence_of(&p.screening, "screening")
            } else {
                evidence_of(&p.validation, "validation")
            };
        } else {
            evidence
                .notes
                .push("no candidate: nothing the tier allows changes the build".into());
        }
        let change = r
            .recommended
            .map(|i| change_of(&r.proposals[i], &worn, &ctx.leek_name));
        let proposals = r
            .proposals
            .iter()
            .map(|p| ProposalLine {
                label: p.candidate.label.clone(),
                tier: tier_name(p.candidate.tier).into(),
                score: p.score,
                validated: p.validated,
            })
            .collect();
        Ok(Reoptimized {
            change,
            evidence,
            proposals,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn build(level: i32, life: i32) -> Build {
        Build {
            level,
            life,
            ..Build::default()
        }
    }

    #[test]
    fn opponents_are_the_nearest_levels_widened_when_too_few() {
        let levels = [10.0, 50.0, 52.0, 60.0, 120.0];
        assert_eq!(nearest(&levels, 51.0, 2.0, 2), vec![1, 2]);
        // Too few within 2 levels for 4: the window doubles until there are.
        assert_eq!(nearest(&levels, 51.0, 2.0, 4), vec![1, 2, 3, 0]);
    }

    #[test]
    fn sides_are_real_compositions_else_synthetic() {
        let mut team = Suite {
            fight_type: FightKind::Team,
            builds: vec![build(50, 1), build(52, 2), build(200, 3), build(210, 4)],
            compositions: vec![vec![0, 1], vec![2, 3]],
            ..default_settings()
        };
        let pools = Pools {
            suites: vec![team.clone()],
            ..Pools::default()
        };
        let (sides, synthetic) = pools.sides(FightKind::Team, &[51, 49], 10, 1);
        assert!(!synthetic);
        assert_eq!(sides, vec![vec![build(50, 1), build(52, 2)]]);
        team.compositions.clear();
        let pools = Pools {
            suites: vec![team],
            ..Pools::default()
        };
        let (sides, synthetic) = pools.sides(FightKind::Team, &[205, 51], 5, 2);
        assert!(synthetic);
        assert_eq!(sides.len(), 2);
        assert!(sides.iter().all(|s| s.len() == 2 && s[0].level >= 200));
        assert!(pools.solo(50, 10, 5).is_empty());
    }
}
