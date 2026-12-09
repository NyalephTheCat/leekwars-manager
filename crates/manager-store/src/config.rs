use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};
use std::str::FromStr;

use serde::{Deserialize, Serialize};

use crate::StoreError;

/// The tier an API key was created with. The site's endpoints each need one of
/// `base` < `player` < `account`, or a logged-in `session` (which no key reaches).
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[serde(rename_all = "lowercase")]
pub enum KeyScope {
    /// Public endpoints only.
    Base,
    /// Reads and the player's own actions (equipment, AIs, loadouts, git pull, forge).
    #[default]
    Player,
    /// Also the account's assets (market purchases with habs, potions, crafting, capital).
    Account,
}

impl fmt::Display for KeyScope {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            KeyScope::Base => "base",
            KeyScope::Player => "player",
            KeyScope::Account => "account",
        })
    }
}

impl FromStr for KeyScope {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, String> {
        match s {
            "base" => Ok(KeyScope::Base),
            "player" => Ok(KeyScope::Player),
            "account" => Ok(KeyScope::Account),
            other => Err(format!(
                "unknown key scope `{other}` (base, player, account)"
            )),
        }
    }
}

/// API settings.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ApiConfig {
    /// API root (tests point it at a local mock server).
    pub base_url: String,
    /// Minimum spacing between requests, across all accounts (default 200 ms: 5 per second).
    pub min_interval_ms: u64,
    /// Default tier of the accounts' API keys (each account may override it).
    pub key_scope: KeyScope,
}

impl Default for ApiConfig {
    fn default() -> Self {
        ApiConfig {
            base_url: "https://leekwars.com/api/".to_owned(),
            min_interval_ms: 200,
            key_scope: KeyScope::Player,
        }
    }
}

/// One account's settings. Accounts are also discovered from `LEEKWARS_TOKEN_<NAME>`
/// variables; this table only adds options.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct AccountConfig {
    /// Tier of this account's API key (default: `[api] key_scope`).
    pub key_scope: Option<KeyScope>,
    /// Opt-in to session-only actions through a logged-in session (`lw session login`).
    pub session: bool,
    /// Login name used by `lw session login` (not a secret; the password is never stored).
    pub login: Option<String>,
    /// Name of the token variable when it is not `LEEKWARS_TOKEN_<NAME>`.
    pub token_var: Option<String>,
}

/// Local paths the features work with.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct WorkspaceConfig {
    /// Fight corpus directory (`YYYY-MM.jsonl.zst` + `sets/`), e.g.
    /// `leekwars-private/data/fights`.
    pub fights_dir: Option<PathBuf>,
    /// Local working tree of the deployed AI (compared with the accounts' files).
    pub ai_dir: Option<PathBuf>,
    /// Folder of that AI on the accounts (a git clone on the site).
    pub ai_folder: Option<String>,
}

/// Forge settings.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ForgeConfig {
    /// Highest break probability (percent, 0 to 100) an alteration may be planned with;
    /// above it the plan is refused (default 25).
    pub max_break_percent: u32,
}

impl Default for ForgeConfig {
    fn default() -> Self {
        ForgeConfig {
            max_break_percent: 2,
        }
    }
}

/// Tier of a re-optimisation: how costly the changes it may propose are (each includes the
/// cheaper ones).
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[serde(rename_all = "lowercase")]
pub enum OptimizeTier {
    /// The unspent capital and the items the account owns free: no purchase, no restat.
    #[default]
    Spend,
    /// Also items bought or crafted (within `habs_cap`).
    Purchases,
    /// Also capital moved with a restat potion.
    Restat,
    /// Also alteration attempts at the forge.
    Forge,
}

impl fmt::Display for OptimizeTier {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            OptimizeTier::Spend => "spend",
            OptimizeTier::Purchases => "purchases",
            OptimizeTier::Restat => "restat",
            OptimizeTier::Forge => "forge",
        })
    }
}

impl FromStr for OptimizeTier {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, String> {
        match s {
            "spend" => Ok(OptimizeTier::Spend),
            "purchases" => Ok(OptimizeTier::Purchases),
            "restat" => Ok(OptimizeTier::Restat),
            "forge" => Ok(OptimizeTier::Forge),
            other => Err(format!(
                "unknown tier `{other}` (spend, purchases, restat, forge)"
            )),
        }
    }
}

/// How the re-optimisation's fights run their AIs (same results; speed differs).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum EngineMode {
    /// The interpreter (slow, nothing to compile).
    Interpreter,
    /// The JIT.
    #[default]
    Jit,
    /// Native plugins compiled once into the lab's cache (fastest on long runs).
    Plugin,
}

/// Where the re-optimisation finds opponents near the leek's level.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PoolSource {
    /// The lab's ledger, else the suite files of the private corpus.
    #[default]
    Auto,
    /// The lab's ledger only.
    Ledger,
    /// The suite files only.
    Corpus,
    /// None: screening against the account's own builds only.
    None,
}

/// Per-leek re-optimisation settings (`[optimize]`): `loadout.optimize` and `lw loadout
/// optimize`, through the lab's planner (feature `lab`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct OptimizeConfig {
    /// Observations per candidate and fight type in the screening.
    pub screening_pairs: u32,
    /// Observations (at most) of the sequential test of each tier's best candidate per fight
    /// type, on fresh seeds; 0: screening only (never "validated").
    pub validation_pairs: u32,
    /// Also propose builds with items bought or crafted.
    pub allow_purchases: bool,
    /// At most this many habs for a purchase proposal.
    pub habs_cap: Option<u64>,
    /// Also propose builds with the capital moved (a restat potion).
    pub allow_restat: bool,
    /// Also plan alteration attempts (reported; the forge has its own plans).
    pub allow_forge: bool,
    /// Seconds one leek may take; the fights are cancelled after it.
    pub timeout: u64,
    /// Worker threads of the fights (0: every CPU).
    pub threads: usize,
    /// How the AIs run.
    pub mode: EngineMode,
    /// Where opponents come from.
    pub pools: PoolSource,
    /// The ledger's connection (`postgresql://…` or `host=… dbname=…`); default:
    /// `$LEEKWARS_LAB_DB`, else the user-level cluster (never started by the manager).
    pub ledger: Option<String>,
    /// Suite files (`*.toml`) to draw opponents from when the ledger is not there; default:
    /// `suites/` of the private corpus (`$LEEKWARS_PRIVATE`, or two levels above
    /// `[workspace] fights_dir`).
    pub suites_dir: Option<PathBuf>,
    /// Opponents are taken within this many levels of the leek (widened when too few).
    pub level_gap: u32,
    /// At most this many opponents (or opponent sides) per fight type.
    pub max_opponents: usize,
}

impl Default for OptimizeConfig {
    fn default() -> Self {
        OptimizeConfig {
            screening_pairs: 24,
            validation_pairs: 200,
            allow_purchases: false,
            habs_cap: None,
            allow_restat: false,
            allow_forge: false,
            timeout: 900,
            threads: 0,
            mode: EngineMode::Jit,
            pools: PoolSource::Auto,
            ledger: None,
            suites_dir: None,
            level_gap: 10,
            max_opponents: 40,
        }
    }
}

impl OptimizeConfig {
    /// The highest tier the config allows (`allow_*`).
    pub fn tier(&self) -> OptimizeTier {
        if self.allow_forge {
            OptimizeTier::Forge
        } else if self.allow_restat {
            OptimizeTier::Restat
        } else if self.allow_purchases {
            OptimizeTier::Purchases
        } else {
            OptimizeTier::Spend
        }
    }
}

/// An action that runs without a separate confirmation, within a scope and limits.
/// Anything outside falls back to plan → confirm.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PreApproval {
    /// A label shown in the log.
    pub name: String,
    /// Action type (`ai.pull`, `ai.assign`, `loadout.apply`, `market.buy`, …).
    pub action: String,
    /// Accounts it covers (`"*"`: all).
    #[serde(default)]
    pub accounts: Vec<String>,
    /// Leeks it covers (ids; empty: any leek of the accounts).
    #[serde(default)]
    pub leeks: Vec<u64>,
    /// Executions of this action allowed per 24 hours (all accounts together).
    #[serde(default)]
    pub max_per_day: Option<u32>,
    /// Habs one plan may spend.
    #[serde(default)]
    pub max_habs: Option<u64>,
    /// Crystals one plan may spend.
    #[serde(default)]
    pub max_crystals: Option<u64>,
    /// Restat potions one plan may use.
    #[serde(default)]
    pub max_potions: Option<u32>,
    /// Garden fights one account may start in 24 hours under this pre-approval (this plan's
    /// fights included). Like the spending limits it defaults to none: a pre-approval of
    /// `garden.fight` covers nothing until it says how many fights.
    #[serde(default)]
    pub max_fights: Option<u32>,
}

impl PreApproval {
    /// Whether the pre-approval covers an account.
    pub fn covers_account(&self, account: &str) -> bool {
        self.accounts.iter().any(|a| a == "*" || a == account)
    }
}

/// Settings of the daily automation (`[daily]`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct DailyConfig {
    /// Time zone whose calendar day a routine runs once in (IANA name). The game's day
    /// (fight counts, tournaments) starts at midnight in Paris.
    pub timezone: String,
}

impl Default for DailyConfig {
    fn default() -> Self {
        DailyConfig {
            timezone: "Europe/Paris".to_owned(),
        }
    }
}

/// The keyword `all` (every remaining fight).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum All {
    /// `"all"`.
    All,
}

/// How many fights a routine step starts: a number, or `"all"` remaining.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(untagged)]
pub enum FightCount {
    /// This many.
    Count(u32),
    /// Every remaining fight.
    All(All),
}

/// A part of a budget: a count, or a proportion (`0.5`, `"50%"`), kept in per mille.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "PortionRaw", into = "PortionRaw")]
pub enum Portion {
    /// This many (an integer in the config).
    Count(u32),
    /// This proportion, in per mille (`0.5` or `"50%"` in the config: 500).
    PerMille(u32),
}

impl Portion {
    /// The part of `budget` (proportions round down; a count is capped by the budget).
    pub fn of(self, budget: u32) -> u32 {
        match self {
            Portion::Count(n) => n.min(budget),
            Portion::PerMille(p) => {
                u32::try_from(u64::from(budget) * u64::from(p) / 1000).unwrap_or(budget)
            }
        }
    }
}

impl fmt::Display for Portion {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Portion::Count(n) => write!(f, "{n}"),
            Portion::PerMille(p) if p % 10 == 0 => write!(f, "{}%", p / 10),
            Portion::PerMille(p) => write!(f, "{}.{}%", p / 10, p % 10),
        }
    }
}

/// How a [`Portion`] is written in the config.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(untagged)]
enum PortionRaw {
    Count(u32),
    Fraction(f64),
    Text(String),
}

impl TryFrom<PortionRaw> for Portion {
    type Error = String;
    fn try_from(raw: PortionRaw) -> Result<Self, String> {
        let per_mille = |x: f64, what: &str| {
            if (0.0..=1.0).contains(&x) {
                Ok(Portion::PerMille((x * 1000.0).round() as u32))
            } else {
                Err(format!(
                    "{what}: a proportion is between 0 and 1 (or 0% and 100%); use an integer for a count"
                ))
            }
        };
        match raw {
            PortionRaw::Count(n) => Ok(Portion::Count(n)),
            PortionRaw::Fraction(x) => per_mille(x, &x.to_string()),
            PortionRaw::Text(t) => {
                let number = t.trim().strip_suffix('%').ok_or_else(|| {
                    format!("`{t}`: a count, a fraction (0.5) or a percentage (\"50%\")")
                })?;
                let x: f64 = number
                    .trim()
                    .parse()
                    .map_err(|_| format!("`{t}`: not a percentage"))?;
                per_mille(x / 100.0, &t)
            }
        }
    }
}

impl From<Portion> for PortionRaw {
    fn from(p: Portion) -> Self {
        match p {
            Portion::Count(n) => PortionRaw::Count(n),
            Portion::PerMille(_) => PortionRaw::Text(p.to_string()),
        }
    }
}

/// What a garden step leaves for the battle royale and boss fights (`keep_for`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KeepFor {
    /// Garden fights kept for the battle royale.
    #[serde(default)]
    pub br: Option<u32>,
    /// Garden fights kept for boss fights.
    #[serde(default)]
    pub boss: Option<u32>,
}

impl KeepFor {
    /// Fights kept in all.
    pub fn total(&self) -> u32 {
        self.br.unwrap_or(0).saturating_add(self.boss.unwrap_or(0))
    }

    /// Nothing is kept.
    pub fn is_empty(&self) -> bool {
        self.br.is_none() && self.boss.is_none()
    }
}

/// One step of a routine: an action and its options. Which options apply depends on the
/// action (`garden.fight`, `garden.buy_fights`, `leek.capital`, `tournament.register`,
/// `tournament.unregister`, `br.register`, `br.unregister`, `ai.pull`, `fights.harvest`); the
/// core checks them.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RoutineStep {
    /// Action.
    pub action: String,
    /// A label for the summary.
    #[serde(default)]
    pub name: Option<String>,
    /// Accounts (`"*"` or empty: every account with an API key).
    #[serde(default)]
    pub accounts: Vec<String>,
    /// Leeks, by id or name (`"*"` or empty: every leek of the accounts).
    #[serde(default)]
    pub leeks: Vec<String>,
    /// `garden.fight`: `solo` (default), `farmer` or `team`.
    #[serde(default)]
    pub target: Option<String>,
    /// `garden.fight`: fights per leek (solo), per account (farmer) or per composition
    /// (team), or `"all"` remaining (shared by the leeks for solo).
    #[serde(default)]
    pub fights: Option<FightCount>,
    /// `garden.fight`: fights each account keeps unspent.
    #[serde(default)]
    pub keep: Option<u32>,
    /// `garden.fight`: how opponents are chosen (`weakest`, `suggested`, `strongest`,
    /// `random`, `predictor`, `batch`).
    #[serde(default)]
    pub policy: Option<String>,
    /// `garden.fight`: how the solo and farmer fights are shared out, instead of `target`:
    /// `solo` (one leek), `farmer`, `solo_balanced` (the leeks), `balanced` (the leeks and
    /// the farmer), `equalize` (the lowest-level leeks first), `todolist` (counts in `todo`).
    #[serde(default)]
    pub behavior: Option<String>,
    /// `garden.fight` (`solo_balanced`, `balanced`, `equalize`): relative shares, by leek
    /// name or id and `farmer` (default 1 each).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub weights: BTreeMap<String, u32>,
    /// `garden.fight` (`todolist`): fights per day, by leek name or id and `farmer`.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub todo: BTreeMap<String, u32>,
    /// `garden.fight`: also start the team fights of the account's compositions.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub team: bool,
    /// `garden.fight`: team fights each composition keeps unspent.
    #[serde(default)]
    pub team_keep: Option<u32>,
    /// `garden.fight`: the part of each composition's team fights of the day to start: a
    /// count, a fraction (`0.5`) or a percentage (`"50%"`); default all of them.
    #[serde(default)]
    pub team_share: Option<Portion>,
    /// `garden.fight`: garden fights left for the battle royale and boss fights
    /// (`{ br = 0, boss = 5 }`), on top of `keep`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub keep_for: Option<KeepFor>,
    /// `garden.fight`, `garden.boss`: `wait` (default: each fight is generated before the
    /// next starts) or `fast` (start as soon as the site accepts).
    #[serde(default)]
    pub pacing: Option<String>,
    /// `garden.fight`, `garden.boss` (with `pacing = "wait"`): stop a leek's fights when it
    /// levels up (default true) and flag it for re-optimisation.
    #[serde(default)]
    pub stop_on_level_up: Option<bool>,
    /// `garden.boss`: the bosses to consider, by id or name (empty: every boss).
    #[serde(default)]
    pub bosses: Vec<String>,
    /// `garden.boss`: the lowest estimated probability of winning a boss fight is started
    /// with (a fraction or a percentage; default 0.8).
    #[serde(default)]
    pub min_win: Option<Portion>,
    /// `leek.capital`: the characteristic unspent capital goes to (`life`, `strength`, …).
    #[serde(default)]
    pub stat: Option<String>,
    /// `tournament.*`: what to register (`leeks`, `farmer`, `teams`; empty: all three).
    #[serde(default)]
    pub entrants: Vec<String>,
    /// `ai.pull`: folder (default: `[workspace] ai_folder`).
    #[serde(default)]
    pub folder: Option<String>,
    /// `ai.pull`: rebase instead of merge.
    #[serde(default)]
    pub rebase: bool,
    /// `fights.harvest`: fights fetched at most (default: every missing one).
    #[serde(default)]
    pub limit: Option<usize>,
}

/// A named sequence of steps (`[[routine]]`), run by `lw routine run <name>`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Routine {
    /// Name (letters, digits, `-` and `_`).
    pub name: String,
    /// What it is for.
    #[serde(default)]
    pub description: Option<String>,
    /// Steps, in order.
    #[serde(default)]
    pub steps: Vec<RoutineStep>,
}

/// The configuration file (`config.toml`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    /// Disable every write, local or remote.
    pub read_only: bool,
    /// A `.env` file holding `LEEKWARS_TOKEN_<NAME>` variables (read, never written).
    pub env_file: Option<PathBuf>,
    /// API settings.
    pub api: ApiConfig,
    /// Workspace paths.
    pub workspace: WorkspaceConfig,
    /// Forge settings.
    pub forge: ForgeConfig,
    /// Per-leek re-optimisation settings.
    pub optimize: OptimizeConfig,
    /// Per-account settings, by account name (lower case).
    pub accounts: BTreeMap<String, AccountConfig>,
    /// Pre-approved actions.
    pub preapproved: Vec<PreApproval>,
    /// Daily automation settings.
    pub daily: DailyConfig,
    /// Routines (`[[routine]]`).
    #[serde(rename = "routine")]
    pub routines: Vec<Routine>,
}

impl Config {
    /// Reads the config; a missing file gives the defaults.
    pub fn load(path: &Path) -> Result<Self, StoreError> {
        let text = match std::fs::read_to_string(path) {
            Ok(text) => text,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Config::default()),
            Err(source) => {
                return Err(StoreError::Io {
                    path: path.to_owned(),
                    source,
                });
            }
        };
        Config::parse(&text).map_err(|message| StoreError::Config {
            path: path.to_owned(),
            message,
        })
    }

    /// Parses config text.
    pub fn parse(text: &str) -> Result<Self, String> {
        toml::from_str(text).map_err(|e| e.to_string())
    }

    /// Writes the config (creating its directory).
    pub fn save(&self, path: &Path) -> Result<(), StoreError> {
        let io = |source| StoreError::Io {
            path: path.to_owned(),
            source,
        };
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(io)?;
        }
        let text = toml::to_string_pretty(self).map_err(|e| StoreError::Config {
            path: path.to_owned(),
            message: e.to_string(),
        })?;
        std::fs::write(path, text).map_err(io)
    }

    /// An account's settings (defaults when it has no table).
    pub fn account(&self, name: &str) -> AccountConfig {
        self.accounts.get(name).cloned().unwrap_or_default()
    }

    /// Tier of an account's API key.
    pub fn key_scope(&self, name: &str) -> KeyScope {
        self.account(name).key_scope.unwrap_or(self.api.key_scope)
    }

    /// A routine by name.
    pub fn routine(&self, name: &str) -> Option<&Routine> {
        self.routines.iter().find(|r| r.name == name)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_a_full_config() {
        let c = Config::parse(
            r#"
            read_only = true
            env_file = "/x/.env"
            [api]
            key_scope = "account"
            [workspace]
            fights_dir = "/p/data/fights"
            ai_folder = "verdant"
            [forge]
            max_break_percent = 10
            [accounts.main]
            session = true
            login = "MyLogin"
            [accounts.alt]
            key_scope = "player"
            [[preapproved]]
            name = "deploy"
            action = "ai.pull"
            accounts = ["*"]
            max_per_day = 10
            "#,
        )
        .unwrap();
        assert!(c.read_only);
        assert_eq!(c.key_scope("main"), KeyScope::Account);
        assert_eq!(c.key_scope("alt"), KeyScope::Player);
        assert!(c.account("main").session);
        assert!(c.preapproved[0].covers_account("beta"));
        assert_eq!(c.api.min_interval_ms, 200);
        assert_eq!(c.forge.max_break_percent, 10);
        assert_eq!(Config::default().forge.max_break_percent, 2);
        assert_eq!(c.optimize, OptimizeConfig::default());
    }

    #[test]
    fn parses_optimize() {
        let c = Config::parse(
            r#"
            [optimize]
            screening_pairs = 8
            validation_pairs = 0
            allow_purchases = true
            habs_cap = 200000
            timeout = 60
            mode = "plugin"
            pools = "corpus"
            suites_dir = "/p/suites"
            "#,
        )
        .unwrap();
        let o = &c.optimize;
        assert_eq!((o.screening_pairs, o.validation_pairs), (8, 0));
        assert_eq!(o.habs_cap, Some(200_000));
        assert_eq!(o.mode, EngineMode::Plugin);
        assert_eq!(o.pools, PoolSource::Corpus);
        assert_eq!(o.tier(), OptimizeTier::Purchases);
        assert_eq!(OptimizeConfig::default().tier(), OptimizeTier::Spend);
        assert_eq!("restat".parse::<OptimizeTier>(), Ok(OptimizeTier::Restat));
        assert!("all".parse::<OptimizeTier>().is_err());
        assert!(OptimizeTier::Spend < OptimizeTier::Forge);
        assert!(Config::parse("[optimize]\nscreening = 3").is_err());
    }

    #[test]
    fn parses_routines() {
        let c = Config::parse(
            r#"
            [daily]
            timezone = "UTC"
            [[preapproved]]
            name = "fights"
            action = "garden.fight"
            accounts = ["*"]
            max_fights = 100
            [[routine]]
            name = "daily"
            steps = [
                { action = "garden.fight", fights = "all", keep = 2, policy = "weakest" },
                { action = "garden.fight", target = "farmer", fights = 5, accounts = ["main"] },
                { action = "tournament.register", entrants = ["leeks", "farmer"] },
            ]
            [[routine]]
            name = "harvest"
            [[routine.steps]]
            action = "fights.harvest"
            limit = 1000
            "#,
        )
        .unwrap();
        assert_eq!(c.daily.timezone, "UTC");
        assert_eq!(c.preapproved[0].max_fights, Some(100));
        let daily = c.routine("daily").unwrap();
        assert_eq!(daily.steps.len(), 3);
        assert_eq!(daily.steps[0].fights, Some(FightCount::All(All::All)));
        assert_eq!(daily.steps[1].fights, Some(FightCount::Count(5)));
        assert_eq!(c.routine("harvest").unwrap().steps[0].limit, Some(1000));
        let b = Config::parse(
            r#"
            [[routine]]
            name = "kinds"
            steps = [
                { action = "garden.fight", behavior = "balanced", weights = { farmer = 2, "MyLeek" = 1 }, team = true, team_keep = 1, pacing = "fast" },
                { action = "garden.fight", behavior = "todolist", todo = { farmer = 20, "12" = 30 } },
                { action = "leek.capital", stat = "life" },
            ]
            "#,
        )
        .unwrap();
        let steps = &b.routine("kinds").unwrap().steps;
        assert_eq!(steps[0].weights["farmer"], 2);
        assert_eq!(steps[0].weights["MyLeek"], 1);
        assert!(steps[0].team);
        assert_eq!(steps[0].team_keep, Some(1));
        assert_eq!(steps[1].todo["12"], 30);
        assert_eq!(steps[2].stat.as_deref(), Some("life"));
        assert_eq!(Config::default().daily.timezone, "Europe/Paris");
        assert!(
            Config::parse(
                "[[routine]]\nname = \"x\"\nsteps = [{ action = \"a\", fights = \"some\" }]"
            )
            .is_err()
        );
        assert!(
            Config::parse("[[routine]]\nname = \"x\"\nsteps = [{ action = \"a\", nope = 1 }]")
                .is_err()
        );
    }

    #[test]
    fn parses_portions_and_reserves() {
        let c = Config::parse(
            r#"
            [[routine]]
            name = "x"
            steps = [
                { action = "garden.fight", team = true, team_share = 0.5, keep_for = { br = 2, boss = 5 } },
                { action = "garden.fight", team = true, team_share = "25%" },
                { action = "garden.fight", team = true, team_share = 3 },
                { action = "garden.boss", min_win = "90%", bosses = ["nasu_samurai"] },
            ]
            "#,
        )
        .unwrap();
        let steps = &c.routine("x").unwrap().steps;
        assert_eq!(steps[0].team_share, Some(Portion::PerMille(500)));
        assert_eq!(steps[0].keep_for.as_ref().unwrap().total(), 7);
        assert_eq!(steps[1].team_share, Some(Portion::PerMille(250)));
        assert_eq!(steps[2].team_share, Some(Portion::Count(3)));
        assert_eq!(steps[3].min_win, Some(Portion::PerMille(900)));
        assert_eq!(Portion::PerMille(500).of(7), 3);
        assert_eq!(Portion::Count(3).of(2), 2);
        assert_eq!(Portion::PerMille(125).to_string(), "12.5%");
        for bad in ["1.5", "\"150%\"", "\"half\"", "\"50\""] {
            let text = format!(
                "[[routine]]\nname = \"x\"\nsteps = [{{ action = \"a\", team_share = {bad} }}]"
            );
            assert!(Config::parse(&text).is_err(), "{bad}");
        }
        assert!(
            Config::parse(
                "[[routine]]\nname = \"x\"\nsteps = [{ action = \"a\", keep_for = { arena = 1 } }]"
            )
            .is_err()
        );
        // Round trip through TOML.
        let text = toml::to_string(&c).unwrap();
        assert_eq!(Config::parse(&text).unwrap(), c);
    }

    #[test]
    fn rejects_unknown_keys() {
        assert!(Config::parse("readonly = true").is_err());
    }

    #[test]
    fn round_trips() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("c/config.toml");
        assert_eq!(Config::load(&path).unwrap(), Config::default());
        let mut c = Config::default();
        c.accounts.insert("a".into(), AccountConfig::default());
        c.save(&path).unwrap();
        assert_eq!(Config::load(&path).unwrap(), c);
    }
}
