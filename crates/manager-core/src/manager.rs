//! The [`Manager`]: accounts, clients, local state, and the plan → confirm engine.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use leekwars_api::{CachePolicy, Client, FarmerLeek, Token};
use leekwars_data::GameData;
use manager_store::{Config, LogEntry, Paths, PlanRow, PlanState, Store};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::sync::OnceCell;

use crate::accounts::{self, Account, AccountInfo};
use crate::clock::{Clock, SystemClock};
use crate::error::{Error, Result};
use crate::features::boss::BossPredictor;
use crate::features::garden::{Opponent, OpponentPredictor, Pacing, target_error};
use crate::features::reopt::LeekOptimizer;
use crate::plan::{
    self, CallResult, Draft, Outcome, PLAN_TTL_SECONDS, ParamValue, Plan, Request, redact,
};
use crate::scope::{Credential, Scope, scope_of};
use crate::secrets::{KeyringStore, SecretStore};

/// A stored plan.
fn plan_from_json(body: &Value) -> Result<Plan> {
    Ok(Plan::deserialize(body).map_err(manager_store::StoreError::from)?)
}

/// How long to wait before starting a garden fight again while the previous one is being
/// generated (the site refuses with `already_has_fight_in_generation`).
const BUSY_RETRY: Duration = Duration::from_secs(2);

/// How many times a garden fight start is retried while the site is busy.
const BUSY_RETRIES: u32 = 15;

/// How many times a garden fight is retried against a new opponent when the site refuses
/// the one chosen (`target_not_in_garden`: the offer changed since it was read).
const TARGET_RETRIES: u32 = 3;

/// How many times the farmer's history is read to find a boss fight the start did not name.
const FIGHT_LOOKUPS: u32 = 10;

/// The first wait between two reads of a started fight's status (the official client's).
const FIGHT_POLL: Duration = Duration::from_secs(1);

/// How long game data is reused from the cache.
const GAME_DATA_MAX_AGE: Duration = Duration::from_secs(24 * 3600);

/// Builder of a [`Manager`].
#[derive(Debug)]
pub struct ManagerBuilder {
    paths: Paths,
    config: Option<Config>,
    read_only: bool,
    secrets: Option<Arc<dyn SecretStore>>,
    clock: Option<Arc<dyn Clock>>,
    tokens: BTreeMap<String, Token>,
    environment: bool,
    predictor: Option<Arc<dyn OpponentPredictor>>,
    boss_predictor: Option<Arc<dyn BossPredictor>>,
    optimizer: Option<Arc<dyn LeekOptimizer>>,
    busy_retry: Duration,
    fight_poll: Duration,
}

impl ManagerBuilder {
    /// Installs a boss fight predictor (instead of the built-in estimate from the account's
    /// recorded boss fights).
    pub fn boss_predictor(mut self, predictor: Arc<dyn BossPredictor>) -> Self {
        self.boss_predictor = Some(predictor);
        self
    }

    /// Installs the per-leek build planner `loadout.optimize` calls.
    pub fn optimizer(mut self, optimizer: Arc<dyn LeekOptimizer>) -> Self {
        self.optimizer = Some(optimizer);
        self
    }

    /// Installs the lab's per-leek re-optimisation ([`crate::LabOptimizer`]) as the planner.
    #[cfg(feature = "lab")]
    pub fn lab_optimizer(self) -> Self {
        self.optimizer(Arc::new(crate::features::optimize::LabOptimizer::new()))
    }

    /// Installs a fight predictor for the `predictor` opponent policy of garden fights.
    pub fn predictor(mut self, predictor: Arc<dyn OpponentPredictor>) -> Self {
        self.predictor = Some(predictor);
        self
    }

    /// How long to wait before retrying a garden fight start while the site is still
    /// generating the previous fight (default 2 s).
    pub fn busy_retry(mut self, wait: Duration) -> Self {
        self.busy_retry = wait;
        self
    }

    /// The first wait between two reads of a started garden fight's status (default 1 s,
    /// growing by half of it up to four times it); tests shorten it.
    pub fn fight_poll(mut self, wait: Duration) -> Self {
        self.fight_poll = wait;
        self
    }

    /// Uses this config instead of reading `paths.config_file`.
    pub fn config(mut self, config: Config) -> Self {
        self.config = Some(config);
        self
    }

    /// Disables every write, local or remote (also set by `read_only = true` in the config).
    pub fn read_only(mut self, read_only: bool) -> Self {
        self.read_only = read_only;
        self
    }

    /// Where session tokens are kept (default: the OS keyring).
    pub fn secrets(mut self, secrets: Arc<dyn SecretStore>) -> Self {
        self.secrets = Some(secrets);
        self
    }

    /// The time source (default: the system clock).
    pub fn clock(mut self, clock: Arc<dyn Clock>) -> Self {
        self.clock = Some(clock);
        self
    }

    /// Adds an account with this API key (tests, embedding).
    pub fn token(mut self, account: &str, token: Token) -> Self {
        self.tokens.insert(account.to_lowercase(), token);
        self
    }

    /// Whether to read `LEEKWARS_TOKEN_<NAME>` from the process environment and the config's
    /// `env_file` (default: yes).
    pub fn environment(mut self, yes: bool) -> Self {
        self.environment = yes;
        self
    }

    /// Opens the manager.
    pub fn build(self) -> Result<Manager> {
        let config = match self.config {
            Some(c) => c,
            None => Config::load(&self.paths.config_file)?,
        };
        let read_only = self.read_only || config.read_only;
        let mut vars = BTreeMap::new();
        if self.environment {
            if let Some(file) = &config.env_file
                && file.exists()
            {
                vars = accounts::read_env_file(file)?;
            }
            vars.extend(accounts::process_vars());
        }
        let accounts = accounts::discover(&config, &vars, &self.tokens);
        let store = if read_only {
            match Store::open_read_only(&self.paths.db_file())? {
                Some(s) => s,
                None => Store::in_memory()?,
            }
        } else {
            Store::open(&self.paths.db_file())?
        };
        let base = Client::builder()
            .base_url(config.api.base_url.clone())
            .min_interval(Duration::from_millis(config.api.min_interval_ms))
            .build()?;
        Ok(Manager {
            paths: self.paths,
            config,
            read_only,
            store: Mutex::new(store),
            accounts,
            secrets: self.secrets.unwrap_or_else(|| Arc::new(KeyringStore)),
            clock: self.clock.unwrap_or_else(|| Arc::new(SystemClock)),
            base,
            game: OnceCell::new(),
            #[cfg(feature = "lab")]
            items: OnceCell::new(),
            predictor: self.predictor,
            boss_predictor: self.boss_predictor,
            optimizer: self.optimizer,
            boss_corpus: std::sync::OnceLock::new(),
            busy_retry: self.busy_retry,
            fight_poll: self.fight_poll,
        })
    }
}

/// A computed plan, and its outcome when a pre-approval let it run at once.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Submitted {
    /// The plan.
    pub plan: Plan,
    /// What it did, if it ran under a pre-approval.
    pub outcome: Option<Outcome>,
}

/// The application core: every front-end (CLI, TUI, web, desktop) calls this and nothing
/// else. Holds the API keys (which never leave it), the local store and the plan engine.
#[derive(Debug)]
pub struct Manager {
    paths: Paths,
    config: Config,
    read_only: bool,
    store: Mutex<Store>,
    accounts: BTreeMap<String, Account>,
    secrets: Arc<dyn SecretStore>,
    clock: Arc<dyn Clock>,
    base: Client,
    game: OnceCell<Arc<GameData>>,
    #[cfg(feature = "lab")]
    items: OnceCell<Arc<lab_loadout::Items>>,
    predictor: Option<Arc<dyn OpponentPredictor>>,
    boss_predictor: Option<Arc<dyn BossPredictor>>,
    optimizer: Option<Arc<dyn LeekOptimizer>>,
    boss_corpus: std::sync::OnceLock<Vec<Value>>,
    busy_retry: Duration,
    fight_poll: Duration,
}

impl Manager {
    /// The corpus's boss fights, read once (see `features::boss`).
    pub(crate) fn boss_corpus(&self) -> &std::sync::OnceLock<Vec<Value>> {
        &self.boss_corpus
    }

    /// A builder over these paths.
    pub fn builder(paths: Paths) -> ManagerBuilder {
        ManagerBuilder {
            paths,
            config: None,
            read_only: false,
            secrets: None,
            clock: None,
            tokens: BTreeMap::new(),
            environment: true,
            predictor: None,
            boss_predictor: None,
            optimizer: None,
            busy_retry: BUSY_RETRY,
            fight_poll: FIGHT_POLL,
        }
    }

    /// The first wait between two reads of a started fight's status.
    pub(crate) fn fight_poll(&self) -> Duration {
        self.fight_poll
    }

    /// The installed boss fight predictor, if any.
    pub(crate) fn boss_predictor(&self) -> Option<Arc<dyn BossPredictor>> {
        self.boss_predictor.clone()
    }

    /// The installed per-leek build planner.
    pub(crate) fn optimizer(&self) -> Option<Arc<dyn LeekOptimizer>> {
        self.optimizer.clone()
    }

    /// The installed fight predictor.
    pub(crate) fn predictor(&self) -> Option<Arc<dyn OpponentPredictor>> {
        self.predictor.clone()
    }

    /// Whether writes are disabled.
    pub fn is_read_only(&self) -> bool {
        self.read_only
    }

    /// The configuration.
    pub fn config(&self) -> &Config {
        &self.config
    }

    /// The paths.
    pub fn paths(&self) -> &Paths {
        &self.paths
    }

    /// The accounts (no secrets).
    pub fn accounts(&self) -> Vec<AccountInfo> {
        self.accounts.values().map(Account::info).collect()
    }

    /// The current time of the manager's clock (Unix seconds): what plan expiry is measured
    /// against.
    pub fn now(&self) -> i64 {
        self.clock.now()
    }

    pub(crate) fn store(&self) -> MutexGuard<'_, Store> {
        // A panic while holding the lock leaves plain data behind: keep using it.
        self.store.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub(crate) fn ensure_writable(&self, what: &str) -> Result<()> {
        if self.read_only {
            Err(Error::ReadOnly(what.to_owned()))
        } else {
            Ok(())
        }
    }

    pub(crate) fn account(&self, name: &str) -> Result<&Account> {
        self.accounts
            .get(&name.to_lowercase())
            .ok_or_else(|| Error::UnknownAccount(name.to_owned()))
    }

    /// Names of every account with an API key.
    pub fn account_names(&self) -> Vec<String> {
        self.accounts
            .values()
            .filter(|a| a.key.is_some())
            .map(|a| a.name.clone())
            .collect()
    }

    /// A client authenticated with an account's API key (with its response cache unless
    /// read-only).
    pub(crate) fn key_client(&self, name: &str) -> Result<Client> {
        let account = self.account(name)?;
        let key = account
            .key
            .clone()
            .ok_or_else(|| Error::NoKey(account.name.clone()))?;
        let cache = (!self.read_only).then(|| self.paths.api_cache(&account.name));
        Ok(self.base.with_token(Some(key), cache))
    }

    /// The stored session token of an account, if it opted in and has one.
    pub(crate) async fn session_token(&self, name: &str) -> Result<Option<Token>> {
        let account = self.account(name)?;
        if !account.session_opt_in {
            return Ok(None);
        }
        let secrets = Arc::clone(&self.secrets);
        let name = account.name.clone();
        let secret = tokio::task::spawn_blocking(move || secrets.get(&name))
            .await
            .map_err(|e| Error::Secrets(e.to_string()))?
            .map_err(Error::Secrets)?;
        Ok(secret.map(Token::new))
    }

    pub(crate) fn secrets(&self) -> Arc<dyn SecretStore> {
        Arc::clone(&self.secrets)
    }

    pub(crate) fn base_client(&self) -> &Client {
        &self.base
    }

    /// A client on an account's session.
    pub(crate) async fn session_client(&self, name: &str) -> Result<Client> {
        let account = self.account(name)?;
        let token = self
            .session_token(name)
            .await?
            .ok_or_else(|| Error::NoSession(account.name.clone()))?;
        Ok(self.base.with_token(Some(token), None))
    }

    pub(crate) async fn client_for(&self, name: &str, via: Credential) -> Result<Client> {
        match via {
            Credential::Key => self.key_client(name),
            Credential::Session => self.session_client(name).await,
        }
    }

    /// A client for reads: the key, else the session.
    pub(crate) async fn reader(&self, name: &str) -> Result<Client> {
        match self.key_client(name) {
            Ok(c) => Ok(c),
            Err(Error::NoKey(_)) => self.session_client(name).await,
            Err(e) => Err(e),
        }
    }

    /// The credential a call to `endpoint` uses for an account: the key when its tier
    /// reaches the endpoint's scope, else the session; an error saying what is missing
    /// otherwise.
    pub(crate) async fn credential(
        &self,
        name: &str,
        endpoint: &str,
    ) -> Result<(Credential, Scope)> {
        let account = self.account(name)?;
        let scope = scope_of(endpoint);
        if account.key.is_some() && scope.allows_key(account.key_scope) {
            return Ok((Credential::Key, scope));
        }
        if self.session_token(name).await?.is_some() {
            return Ok((Credential::Session, scope));
        }
        let hint = match scope {
            Scope::Session if !account.session_opt_in => format!(
                " (opt in with `session = true` under [accounts.{}], then `lw session login`)",
                account.name
            ),
            Scope::Session => format!(
                " (log in with `lw session login --account {}`)",
                account.name
            ),
            _ => format!(
                " (raise the key's tier and set `key_scope` under [accounts.{}], or log in a session)",
                account.name
            ),
        };
        Err(Error::NeedsScope {
            account: account.name.clone(),
            endpoint: endpoint.to_owned(),
            needed: scope,
            key: account.key_scope,
            hint,
        })
    }

    /// Game data (`data/get-all`), cached for a day.
    pub async fn game_data(&self) -> Result<Arc<GameData>> {
        self.game
            .get_or_try_init(|| async {
                let cache = (!self.read_only).then(|| self.paths.api_cache("public"));
                let policy = if self.read_only {
                    CachePolicy::Bypass
                } else {
                    CachePolicy::MaxAge(GAME_DATA_MAX_AGE)
                };
                let client = self.base.with_token(None, cache);
                Ok::<_, Error>(Arc::new(client.game_data(policy).await?.data))
            })
            .await
            .cloned()
    }

    /// The equipment catalogue of lab-loadout.
    #[cfg(feature = "lab")]
    pub(crate) async fn items(&self) -> Result<Arc<lab_loadout::Items>> {
        self.items
            .get_or_try_init(|| async {
                let game = self.game_data().await?;
                Ok::<_, Error>(Arc::new(lab_loadout::Items::new((*game).clone())))
            })
            .await
            .cloned()
    }

    /// An item's name from the game data (`#<id>` if unknown).
    pub(crate) fn item_name(game: &GameData, template: i32) -> String {
        u16::try_from(template)
            .ok()
            .and_then(|t| game.items.get(leekwars_data::ItemId::new(t)))
            .map_or_else(|| format!("#{template}"), |i| i.name.clone())
    }

    /// A leek of an account, by id or name.
    pub async fn find_leek(&self, account: &str, leek: &str) -> Result<FarmerLeek> {
        let farmer = self.key_client(account)?.farmer().await?;
        farmer
            .leeks
            .into_values()
            .find(|l| l.id.to_string() == leek || l.name.eq_ignore_ascii_case(leek))
            .ok_or_else(|| Error::UnknownLeek {
                account: account.to_owned(),
                leek: leek.to_owned(),
            })
    }

    fn log(&self, plan: &Plan, event: &str, detail: Value) -> Result<()> {
        if self.read_only {
            return Ok(());
        }
        let executed = event == "executed";
        self.store().append_log(&LogEntry {
            seq: 0,
            at: self.now(),
            plan_id: Some(plan.id.clone()),
            action: plan.action.clone(),
            accounts: plan.accounts.clone(),
            event: event.to_owned(),
            detail,
            habs: if executed { plan.cost.habs } else { 0 },
            crystals: if executed { plan.cost.crystals } else { 0 },
        })?;
        Ok(())
    }

    fn new_id(&self, hash: &str) -> Result<String> {
        let store = self.store();
        for salt in 0u32.. {
            let seed = format!(
                "{hash}:{}:{salt}:{:?}",
                self.now(),
                std::time::Instant::now()
            );
            let id = plan::hex(&Sha256::digest(seed.as_bytes())[..4]);
            if store.plan(&id)?.is_none() {
                return Ok(id);
            }
        }
        unreachable!("an unbounded search finds a free id")
    }

    /// Computes a plan. It is stored (pending, valid 15 minutes) unless the manager is
    /// read-only, in which case it is a dry run that cannot be confirmed.
    pub async fn plan(&self, request: Request) -> Result<Plan> {
        self.make_plan(request, !self.read_only).await
    }

    /// Computes a plan without storing it (a dry run that cannot be confirmed), with the
    /// pre-approval that would cover it.
    pub async fn preview(&self, request: Request) -> Result<Plan> {
        self.make_plan(request, false).await
    }

    async fn make_plan(&self, request: Request, store: bool) -> Result<Plan> {
        let draft = self.draft(&request).await?;
        let input_hash = plan::input_hash(&request, &draft);
        let now = self.now();
        let id = if store {
            self.new_id(&input_hash)?
        } else {
            format!("dry-{}", &input_hash[..8])
        };
        let mut plan = Plan {
            id,
            title: plan::title(&request, &draft),
            risks: plan::risks(&request, &draft),
            action: request.action().to_owned(),
            accounts: request.accounts(),
            created_at: now,
            expires_at: now + PLAN_TTL_SECONDS,
            input_hash,
            inputs: draft.inputs,
            calls: draft.calls,
            changes: draft.changes,
            warnings: draft.warnings,
            cost: draft.cost,
            state: PlanState::Pending,
            saved: store,
            preapproval: None,
            request,
        };
        plan.preapproval = self.preapproval_for(&plan)?;
        if plan.saved {
            self.store().insert_plan(&PlanRow {
                id: plan.id.clone(),
                action: plan.action.clone(),
                accounts: plan.accounts.clone(),
                created_at: plan.created_at,
                expires_at: plan.expires_at,
                input_hash: plan.input_hash.clone(),
                state: PlanState::Pending,
                body: serde_json::to_value(&plan).map_err(manager_store::StoreError::from)?,
                result: None,
                executed_at: None,
            })?;
            self.log(&plan, "planned", json!({"calls": plan.calls.len()}))?;
        }
        Ok(plan)
    }

    /// Plans a request and, when a pre-approval covers it, confirms it at once.
    pub async fn submit(&self, request: Request) -> Result<Submitted> {
        let plan = self.plan(request).await?;
        let outcome = match (&plan.preapproval, plan.saved, plan.calls.is_empty()) {
            (Some(name), true, false) => Some(self.confirm_as(&plan.id, Some(name.clone())).await?),
            _ => None,
        };
        let plan = if outcome.is_some() {
            self.plan_by_id(&plan.id)?
        } else {
            plan
        };
        Ok(Submitted { plan, outcome })
    }

    /// The pre-approval covering a plan, if any: same action type, every account and leek in
    /// its scope, the cost within its limits (habs, crystals and potions default to none),
    /// and fewer executions in the last 24 hours than its daily maximum.
    fn preapproval_for(&self, plan: &Plan) -> Result<Option<String>> {
        let leeks = plan.request.leeks();
        for p in &self.config.preapproved {
            let covered = p.action == plan.action
                && plan.accounts.iter().all(|a| p.covers_account(a))
                && (p.leeks.is_empty() || leeks.iter().all(|l| p.leeks.contains(l)))
                && plan.cost.habs <= p.max_habs.unwrap_or(0)
                && plan.cost.crystals <= p.max_crystals.unwrap_or(0)
                && plan.cost.potions <= p.max_potions.unwrap_or(0)
                && plan.cost.fights <= p.max_fights.unwrap_or(0);
            if !covered {
                continue;
            }
            if plan.cost.fights > 0 {
                let max = p.max_fights.unwrap_or(0);
                let since = self.now() - 24 * 3600;
                let mut within = true;
                for account in &plan.accounts {
                    within &= self.fights_started_since(account, since)? + plan.cost.fights <= max;
                }
                if !within {
                    continue;
                }
            }
            if let Some(max) = p.max_per_day {
                let done = self
                    .store()
                    .executions_since(&plan.action, self.now() - 24 * 3600)?;
                if done >= max {
                    continue;
                }
            }
            return Ok(Some(p.name.clone()));
        }
        Ok(None)
    }

    /// A stored plan.
    pub fn plan_by_id(&self, id: &str) -> Result<Plan> {
        let row = self
            .store()
            .plan(id)?
            .ok_or_else(|| Error::UnknownPlan(id.to_owned()))?;
        let mut plan = plan_from_json(&row.body)?;
        plan.state = row.state;
        Ok(plan)
    }

    /// Stored plans, newest first (pending only unless `all`). Pending plans past their
    /// expiry are marked expired.
    pub fn plans(&self, all: bool) -> Result<Vec<Plan>> {
        let now = self.now();
        let rows = self.store().plans(true)?;
        let mut out = Vec::new();
        for row in rows {
            let mut state = row.state;
            if state == PlanState::Pending && now > row.expires_at && !self.read_only {
                self.store()
                    .transition(&row.id, PlanState::Pending, PlanState::Expired)?;
                state = PlanState::Expired;
            }
            if !all && state != PlanState::Pending {
                continue;
            }
            let mut plan = plan_from_json(&row.body)?;
            plan.state = state;
            out.push(plan);
        }
        Ok(out)
    }

    /// Discards a pending plan.
    pub fn discard(&self, id: &str) -> Result<()> {
        self.ensure_writable("discarding a plan")?;
        let plan = self.plan_by_id(id)?;
        if !self
            .store()
            .transition(id, PlanState::Pending, PlanState::Discarded)?
        {
            return Err(Error::PlanNotPending {
                id: id.to_owned(),
                state: plan.state,
            });
        }
        self.log(&plan, "discarded", json!({}))
    }

    /// Confirms a plan: refuses if read-only, unknown, not pending or expired; recomputes it
    /// and refuses (marking it stale) if its input hash changed; otherwise claims it
    /// atomically (so it runs at most once), sends its calls in order (stopping at the first
    /// failure, except for a garden fight refused for its opponent: the next fight still
    /// runs) and logs the outcome.
    pub async fn confirm(&self, id: &str) -> Result<Outcome> {
        self.confirm_as(id, None).await
    }

    async fn confirm_as(&self, id: &str, preapproval: Option<String>) -> Result<Outcome> {
        self.ensure_writable("confirming a plan")?;
        let plan = self.plan_by_id(id)?;
        if plan.state != PlanState::Pending {
            return Err(Error::PlanNotPending {
                id: id.to_owned(),
                state: plan.state,
            });
        }
        if self.now() > plan.expires_at {
            self.store()
                .transition(id, PlanState::Pending, PlanState::Expired)?;
            self.log(&plan, "expired", json!({}))?;
            return Err(Error::PlanExpired(id.to_owned()));
        }
        let draft = self.draft(&plan.request).await?;
        let now_hash = plan::input_hash(&plan.request, &draft);
        if now_hash != plan.input_hash {
            self.store()
                .transition(id, PlanState::Pending, PlanState::Stale)?;
            self.log(&plan, "stale", json!({"hash": now_hash}))?;
            return Err(Error::PlanStale {
                id: id.to_owned(),
                planned: plan.input_hash[..12].to_owned(),
                now: now_hash[..12].to_owned(),
            });
        }
        if !self
            .store()
            .transition(id, PlanState::Pending, PlanState::Executing)?
        {
            let state = self.plan_by_id(id)?.state;
            return Err(Error::PlanNotPending {
                id: id.to_owned(),
                state,
            });
        }
        // Fight plans: the possessions before and after are the loot.
        let fights = matches!(
            plan.request,
            Request::GardenFight { .. } | Request::GardenBoss { .. }
        );
        let account = plan.accounts.first().cloned().unwrap_or_default();
        let before = if fights {
            self.possessions(&account).await.ok()
        } else {
            None
        };
        let (results, stopped) = self.execute(&plan).await;
        let (loot, unlocks) = match before {
            Some(b) => self.plan_loot(&plan.id, &account, &b).await,
            None => (Vec::new(), Vec::new()),
        };
        let state = if results.iter().all(|r| r.ok)
            && (results.len() == plan.calls.len() || stopped.is_some())
        {
            PlanState::Executed
        } else {
            PlanState::Failed
        };
        let outcome = Outcome {
            plan_id: id.to_owned(),
            state,
            results,
            preapproval,
            stopped,
            loot,
            unlocks,
        };
        let value = serde_json::to_value(&outcome).map_err(manager_store::StoreError::from)?;
        self.store().finish_plan(id, state, &value, self.now())?;
        self.log(
            &plan,
            state.as_str(),
            json!({"preapproval": outcome.preapproval, "calls": outcome.results.len()}),
        )?;
        if state == PlanState::Executed {
            self.after_execution(&plan, &outcome)?;
        }
        Ok(outcome)
    }

    /// Sends a plan's calls in order. A failure stops the rest, except in a plan of garden
    /// fights, where a fight refused for its opponent (or while the site was still busy) is
    /// reported and the next fight still runs. Garden and boss fights with `wait` pacing are
    /// followed: each fight's report gives the account's leeks' levels and drops (recorded
    /// as loot); a level-up raises the leek's re-optimisation flag and, with
    /// `stop_on_level_up`, stops the plan (the second value says why).
    async fn execute(&self, plan: &Plan) -> (Vec<CallResult>, Option<String>) {
        let (pacing, stop_on_level_up) = match &plan.request {
            Request::GardenFight {
                pacing,
                stop_on_level_up,
                ..
            }
            | Request::GardenBoss {
                pacing,
                stop_on_level_up,
                ..
            } => (Some(*pacing), *stop_on_level_up),
            _ => (None, false),
        };
        let boss = matches!(plan.request, Request::GardenBoss { .. });
        let account = plan.accounts.first().cloned().unwrap_or_default();
        // The account's leeks and their levels, and the fights already in its history.
        let mut watch = None;
        if pacing == Some(Pacing::Wait)
            && let Ok(client) = self.reader(&account).await
            && let Ok(farmer) = client.farmer().await
        {
            let leeks: BTreeMap<u64, (String, u16)> = farmer
                .leeks
                .values()
                .map(|l| (l.id, (l.name.clone(), l.level)))
                .collect();
            watch = Some((leeks, crate::features::boss::history_ids(&farmer)));
        }
        let mut results: Vec<CallResult> = Vec::new();
        let mut stopped = None;
        for (i, call) in plan.calls.iter().enumerate() {
            let fight = call
                .params
                .iter()
                .any(|p| matches!(p.value, ParamValue::Opponent { .. }));
            match self.send_call(call, &results).await {
                Ok((mut response, opponent)) => {
                    redact(&mut response);
                    if let (Some(opponent), Value::Object(map)) = (opponent, &mut response) {
                        // Which opponent was chosen (the plan only names the policy).
                        map.insert(
                            "opponent".to_owned(),
                            serde_json::to_value(opponent).unwrap_or(Value::Null),
                        );
                    }
                    if !response.is_object() {
                        response = json!({"answer": response});
                    }
                    // Wait until the fight is generated: its result is known, the leeks'
                    // levels are up to date, and the garden offers its next opponents.
                    if let Some((leeks, history)) = &mut watch {
                        let level_ups = self
                            .follow_fight(&account, boss, &mut response, leeks, history)
                            .await;
                        if !level_ups.is_empty() && stop_on_level_up && i + 1 < plan.calls.len() {
                            stopped = Some(format!("{}: fights stopped", level_ups.join(", ")));
                        }
                    }
                    results.push(CallResult {
                        call: i,
                        ok: true,
                        response,
                        error: None,
                    });
                    if stopped.is_some() {
                        break;
                    }
                }
                Err(e) => {
                    let message = e.to_string();
                    let go_on = fight
                        && matches!(&e, Error::Api(leekwars_api::ApiError::Api { error, .. })
                            if target_error(error) || error.contains("already_has_fight_in_generation"));
                    results.push(CallResult {
                        call: i,
                        ok: false,
                        response: Value::Null,
                        error: Some(message),
                    });
                    if !go_on {
                        break;
                    }
                }
            }
        }
        (results, stopped)
    }

    /// Follows a started fight (`wait` pacing): finds its id (a boss fight start may not name
    /// it: the farmer's history does), waits until it is generated, then reads the account's
    /// leeks' levels and drops from its report (or the farmer, when there is no report).
    /// Adds `generated`, `level_ups` and `loot` to the answer, records the loot and raises
    /// the re-optimisation flags. Returns the level-ups in words (`Sprout 50 → 51`).
    async fn follow_fight(
        &self,
        account: &str,
        boss: bool,
        response: &mut Value,
        leeks: &mut BTreeMap<u64, (String, u16)>,
        history: &mut BTreeMap<u64, i32>,
    ) -> Vec<String> {
        let mut id = response.get("fight").and_then(Value::as_u64);
        if id.is_none()
            && boss
            && let Ok(client) = self.reader(account).await
        {
            // The start answered no id: the newest boss fight of the history not seen before.
            for _ in 0..FIGHT_LOOKUPS {
                if let Ok(farmer) = client.farmer().await {
                    let now = crate::features::boss::history_ids(&farmer);
                    id = now
                        .iter()
                        .filter(|(f, kind)| !history.contains_key(f) && **kind == 4)
                        .map(|(f, _)| *f)
                        .max();
                    if id.is_some() {
                        break;
                    }
                }
                tokio::time::sleep(self.fight_poll).await;
            }
            if let (Some(f), Value::Object(map)) = (id, &mut *response) {
                map.insert("fight".to_owned(), json!(f));
            }
        }
        let ours: Vec<u64> = leeks.keys().copied().collect();
        let mut levels = BTreeMap::new();
        if let Some(f) = id {
            history.insert(f, if boss { 4 } else { 0 });
            if let Some(body) = self.wait_for_fight(account, f).await {
                let (l, drops) = crate::features::loot::from_report(&body, &ours);
                levels = l;
                if let Value::Object(map) = &mut *response {
                    map.insert(
                        "generated".to_owned(),
                        json!({"status": body.get("status").and_then(Value::as_i64).unwrap_or(0),
                               "winner": body.get("winner").and_then(Value::as_i64).unwrap_or(-1)}),
                    );
                    if !drops.is_empty() {
                        map.insert("loot".to_owned(), json!(drops));
                    }
                }
                if !drops.is_empty() {
                    let rows: Vec<manager_store::LootRow> = drops
                        .iter()
                        .map(|(&template, &quantity)| manager_store::LootRow {
                            account: account.to_owned(),
                            source: format!("fight:{f}"),
                            template,
                            quantity,
                            at: self.now(),
                        })
                        .collect();
                    let _ = self.store().add_loot(&rows);
                }
            }
        }
        if levels.is_empty()
            && let Ok(client) = self.reader(account).await
            && let Ok(farmer) = client.farmer().await
        {
            levels = farmer.leeks.values().map(|l| (l.id, l.level)).collect();
        }
        let mut ups = Vec::new();
        let mut list = Vec::new();
        for (leek, new) in levels {
            let Some((name, old)) = leeks.get_mut(&leek) else {
                continue;
            };
            if new > *old {
                let _ = self.flag_reopt(
                    account,
                    leek,
                    name,
                    format!("level {old} → {new}"),
                    Some((*old, new)),
                );
                ups.push(format!("{name} {old} → {new}"));
                list.push(json!({"leek": leek, "name": name, "from": *old, "to": new}));
                *old = new;
            }
        }
        if !list.is_empty()
            && let Value::Object(map) = response
        {
            map.insert("level_ups".to_owned(), Value::Array(list));
        }
        ups
    }

    /// Sends one call: its parameters resolved from earlier answers, a garden opponent
    /// chosen from the offer read just before. A fight start is sent again while the site
    /// generates the previous fight, and against a newly read opponent when the one chosen
    /// is no longer offered.
    async fn send_call(
        &self,
        call: &crate::plan::Call,
        results: &[CallResult],
    ) -> Result<(Value, Option<Opponent>)> {
        let client = self.client_for(&call.account, call.via).await?;
        let mut busy = 0;
        let mut stale = 0;
        loop {
            let mut chosen = None;
            let mut form: Vec<(String, String)> = Vec::new();
            for p in &call.params {
                let value = match &p.value {
                    ParamValue::Text(t) => t.clone(),
                    ParamValue::FromCall { call, pointer } => {
                        let v = results
                            .get(*call)
                            .and_then(|r| r.response.pointer(pointer))
                            .ok_or_else(|| {
                                Error::Refused(format!(
                                    "{}: no `{pointer}` in the answer of call {}",
                                    p.name,
                                    call + 1
                                ))
                            })?;
                        match v {
                            Value::String(s) => s.clone(),
                            other => other.to_string(),
                        }
                    }
                    ParamValue::Opponent { target, policy } => {
                        let opponent = self.choose_opponent(&call.account, target, *policy).await?;
                        let id = opponent.id.to_string();
                        chosen = Some(opponent);
                        id
                    }
                    ParamValue::Json { value, fills } => {
                        ParamValue::json_text(value, fills, |call, pointer| {
                            results
                                .get(call)
                                .and_then(|r| r.response.pointer(pointer))
                                .cloned()
                        })
                        .map_err(|e| Error::Refused(format!("{}: {e}", p.name)))?
                    }
                };
                form.push((p.name.clone(), value));
            }
            let pairs: Vec<(&str, &str)> =
                form.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
            let fight = call.endpoint.starts_with("garden/start-");
            match client
                .send_form::<Value>(call.method.into(), &call.endpoint, &pairs)
                .await
            {
                Ok(response) => return Ok((response, chosen)),
                // The site generates one fight at a time: wait for the previous one (and read
                // the opponents again: the offer changes once it is generated).
                Err(leekwars_api::ApiError::Api { error, .. })
                    if fight
                        && error.contains("already_has_fight_in_generation")
                        && busy < BUSY_RETRIES =>
                {
                    busy += 1;
                    tokio::time::sleep(self.busy_retry).await;
                }
                // The opponent left the offer since it was read: choose again (a refused
                // start costs no fight).
                Err(leekwars_api::ApiError::Api { error, .. })
                    if chosen.is_some() && target_error(&error) && stale < TARGET_RETRIES =>
                {
                    stale += 1;
                    tokio::time::sleep(self.busy_retry).await;
                }
                Err(e) => return Err(e.into()),
            }
        }
    }

    fn after_execution(&self, plan: &Plan, outcome: &Outcome) -> Result<()> {
        // A build applied, or the capital spent as a re-optimisation proposed: the leek's
        // build was optimised again.
        if let Request::LoadoutApply { account, leek, .. }
        | Request::LeekCapital {
            account,
            leek,
            evidence: Some(_),
            ..
        } = &plan.request
        {
            self.store().clear_reopt(account, *leek, self.now())?;
        }
        if let Request::AiPull { folder, .. } = &plan.request {
            for (call, result) in plan.calls.iter().zip(&outcome.results) {
                self.store().record_deploy(&manager_store::DeployRow {
                    at: self.now(),
                    account: call.account.clone(),
                    folder: folder.clone(),
                    plan_id: Some(plan.id.clone()),
                    detail: result.response.clone(),
                })?;
            }
        }
        Ok(())
    }

    /// The local log, newest first.
    pub fn history(&self, limit: u32) -> Result<Vec<LogEntry>> {
        Ok(self.store().log(limit)?)
    }

    async fn draft(&self, request: &Request) -> Result<Draft> {
        crate::features::draft(self, request).await
    }
}
