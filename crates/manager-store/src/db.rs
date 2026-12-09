use std::fmt;
use std::path::Path;
use std::str::FromStr;

use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::StoreError;

/// Schema migrations, applied in order; `PRAGMA user_version` is the number applied.
const MIGRATIONS: &[&str] = &[
    r#"
CREATE TABLE accounts (
    name        TEXT PRIMARY KEY,
    farmer_id   INTEGER,
    farmer_name TEXT,
    leeks       INTEGER NOT NULL DEFAULT 0,
    updated_at  INTEGER NOT NULL
);
CREATE TABLE plans (
    id          TEXT PRIMARY KEY,
    action      TEXT NOT NULL,
    accounts    TEXT NOT NULL,
    created_at  INTEGER NOT NULL,
    expires_at  INTEGER NOT NULL,
    input_hash  TEXT NOT NULL,
    state       TEXT NOT NULL,
    body        TEXT NOT NULL,
    result      TEXT,
    executed_at INTEGER
);
CREATE INDEX plans_state ON plans(state);
CREATE TABLE log (
    seq      INTEGER PRIMARY KEY AUTOINCREMENT,
    at       INTEGER NOT NULL,
    plan_id  TEXT,
    action   TEXT NOT NULL,
    accounts TEXT NOT NULL,
    event    TEXT NOT NULL,
    detail   TEXT NOT NULL,
    habs     INTEGER NOT NULL DEFAULT 0,
    crystals INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX log_action ON log(action, event, at);
CREATE TABLE deploys (
    seq     INTEGER PRIMARY KEY AUTOINCREMENT,
    at      INTEGER NOT NULL,
    account TEXT NOT NULL,
    folder  TEXT NOT NULL,
    plan_id TEXT,
    detail  TEXT NOT NULL
);
"#,
    r#"
CREATE TABLE routine_events (
    seq     INTEGER PRIMARY KEY AUTOINCREMENT,
    routine TEXT NOT NULL,
    day     TEXT NOT NULL,
    item    TEXT NOT NULL,
    state   TEXT NOT NULL,
    plan_id TEXT,
    fights  INTEGER NOT NULL DEFAULT 0,
    at      INTEGER NOT NULL,
    detail  TEXT NOT NULL
);
CREATE INDEX routine_events_day ON routine_events(routine, day, item);
CREATE TABLE routine_runs (
    seq         INTEGER PRIMARY KEY AUTOINCREMENT,
    routine     TEXT NOT NULL,
    day         TEXT NOT NULL,
    started_at  INTEGER NOT NULL,
    finished_at INTEGER NOT NULL,
    summary     TEXT NOT NULL
);
CREATE TABLE routine_locks (
    routine TEXT PRIMARY KEY,
    since   INTEGER NOT NULL
);
CREATE TABLE harvest_queue (
    fight_id   INTEGER PRIMARY KEY,
    account    TEXT NOT NULL,
    queued_at  INTEGER NOT NULL,
    attempts   INTEGER NOT NULL DEFAULT 0,
    last_error TEXT
);
CREATE TABLE harvest_state (
    account  TEXT PRIMARY KEY,
    last_run INTEGER NOT NULL,
    seen     INTEGER NOT NULL
);
"#,
    r#"
CREATE TABLE leek_needs_reopt (
    seq        INTEGER PRIMARY KEY AUTOINCREMENT,
    account    TEXT NOT NULL,
    leek       INTEGER NOT NULL,
    leek_name  TEXT NOT NULL,
    reason     TEXT NOT NULL,
    from_level INTEGER,
    to_level   INTEGER,
    at         INTEGER NOT NULL,
    cleared_at INTEGER
);
CREATE INDEX leek_needs_reopt_open ON leek_needs_reopt(account, leek, cleared_at);
CREATE TABLE account_loot (
    seq      INTEGER PRIMARY KEY AUTOINCREMENT,
    account  TEXT NOT NULL,
    source   TEXT NOT NULL,
    template INTEGER NOT NULL,
    quantity INTEGER NOT NULL,
    at       INTEGER NOT NULL
);
CREATE INDEX account_loot_at ON account_loot(account, at);
"#,
    r#"
ALTER TABLE leek_needs_reopt ADD COLUMN note TEXT;
"#,
];

/// Lifecycle of a plan.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlanState {
    /// Waiting for confirmation.
    Pending,
    /// Claimed by a confirmation; its calls are being sent.
    Executing,
    /// Every call succeeded.
    Executed,
    /// A call failed; the calls after it were not sent. Never retried.
    Failed,
    /// Recomputed at confirmation with a different input hash: nothing was sent.
    Stale,
    /// Not confirmed in time.
    Expired,
    /// Discarded by the user.
    Discarded,
}

impl PlanState {
    /// Every state.
    pub const ALL: [PlanState; 7] = [
        PlanState::Pending,
        PlanState::Executing,
        PlanState::Executed,
        PlanState::Failed,
        PlanState::Stale,
        PlanState::Expired,
        PlanState::Discarded,
    ];

    /// The stored name.
    pub fn as_str(self) -> &'static str {
        match self {
            PlanState::Pending => "pending",
            PlanState::Executing => "executing",
            PlanState::Executed => "executed",
            PlanState::Failed => "failed",
            PlanState::Stale => "stale",
            PlanState::Expired => "expired",
            PlanState::Discarded => "discarded",
        }
    }
}

impl fmt::Display for PlanState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for PlanState {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, String> {
        PlanState::ALL
            .into_iter()
            .find(|p| p.as_str() == s)
            .ok_or_else(|| format!("unknown plan state `{s}`"))
    }
}

/// A row of the accounts index.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccountRow {
    /// Account name.
    pub name: String,
    /// Farmer id, once seen.
    pub farmer_id: Option<u64>,
    /// Farmer name, once seen.
    pub farmer_name: Option<String>,
    /// Number of leeks.
    pub leeks: u32,
    /// Last refresh (Unix seconds).
    pub updated_at: i64,
}

/// A stored plan. The plan itself is opaque JSON owned by `manager-core`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PlanRow {
    /// Plan id.
    pub id: String,
    /// Action type (`ai.pull`, …).
    pub action: String,
    /// Accounts it touches.
    pub accounts: Vec<String>,
    /// Creation time (Unix seconds).
    pub created_at: i64,
    /// Expiry time (Unix seconds).
    pub expires_at: i64,
    /// Hash of the inputs it was computed from.
    pub input_hash: String,
    /// State.
    pub state: PlanState,
    /// The plan.
    pub body: Value,
    /// Execution outcome, once run.
    pub result: Option<Value>,
    /// Execution time.
    pub executed_at: Option<i64>,
}

/// An entry of the local log.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LogEntry {
    /// Sequence number (0 before insertion).
    pub seq: i64,
    /// Time (Unix seconds).
    pub at: i64,
    /// Plan concerned.
    pub plan_id: Option<String>,
    /// Action type.
    pub action: String,
    /// Accounts concerned.
    pub accounts: Vec<String>,
    /// What happened (`planned`, `executed`, `failed`, `stale`, `expired`, `discarded`…).
    pub event: String,
    /// Details (JSON, never secrets).
    pub detail: Value,
    /// Habs spent.
    pub habs: u64,
    /// Crystals spent.
    pub crystals: u64,
}

/// An AI deployment: a folder pulled on an account.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DeployRow {
    /// Time (Unix seconds).
    pub at: i64,
    /// Account.
    pub account: String,
    /// Folder on the account.
    pub folder: String,
    /// Plan that did it.
    pub plan_id: Option<String>,
    /// What the server answered (changed files, head…).
    pub detail: Value,
}

/// What a routine did with one item (a step's request for one account, leek…) on a day.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RoutineEvent {
    /// Routine name.
    pub routine: String,
    /// Day (`YYYY-MM-DD` in the routine time zone).
    pub day: String,
    /// Item key (step index and what it acts on).
    pub item: String,
    /// What happened (`executed`, `pending`, `failed`, `nothing`, `refused`, `error`…).
    pub state: String,
    /// The plan, if one was made.
    pub plan_id: Option<String>,
    /// Garden fights started.
    pub fights: u32,
    /// Time (Unix seconds).
    pub at: i64,
    /// Details (JSON, never secrets).
    pub detail: Value,
}

/// A routine run's summary.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RoutineRunRow {
    /// Sequence number.
    pub seq: i64,
    /// Routine name.
    pub routine: String,
    /// Day it ran for.
    pub day: String,
    /// Start (Unix seconds).
    pub started_at: i64,
    /// End (Unix seconds).
    pub finished_at: i64,
    /// The run's report (JSON owned by `manager-core`).
    pub summary: Value,
}

/// A fight waiting to be fetched into the corpus.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct QueuedFight {
    /// Fight id.
    pub fight_id: u64,
    /// Account whose history listed it.
    pub account: String,
    /// When it was queued (Unix seconds).
    pub queued_at: i64,
    /// Failed fetch attempts.
    pub attempts: u32,
}

/// A leek whose build should be optimised again: it levelled up, or the account got an
/// item or a craft it could use.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReoptFlag {
    /// Sequence number (0 before insertion).
    pub seq: i64,
    /// Account.
    pub account: String,
    /// Leek id.
    pub leek: u64,
    /// Leek name.
    pub leek_name: String,
    /// Why (`level 120 → 121`, `new item magnum`, `craft of X now possible`).
    pub reason: String,
    /// Level before (level-ups).
    pub from_level: Option<u16>,
    /// Level after (level-ups).
    pub to_level: Option<u16>,
    /// When it was raised (Unix seconds).
    pub at: i64,
    /// When it was cleared (the build re-optimised), if it was.
    pub cleared_at: Option<i64>,
    /// What the last re-optimisation found while the flag stays open (no improvement…);
    /// raising the flag again (a new level-up) removes it.
    #[serde(default)]
    pub note: Option<String>,
}

/// An item an account gained (or lost) over a run or a fight.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LootRow {
    /// Account.
    pub account: String,
    /// What it came from (`fight:<id>`, `run:<routine>:<day>`).
    pub source: String,
    /// Item template.
    pub template: i32,
    /// Copies gained (negative: spent).
    pub quantity: i64,
    /// Time (Unix seconds).
    pub at: i64,
}

/// The manager's SQLite database.
#[derive(Debug)]
pub struct Store {
    conn: Connection,
}

fn join(accounts: &[String]) -> String {
    accounts.join(",")
}

fn split(accounts: &str) -> Vec<String> {
    accounts
        .split(',')
        .filter(|a| !a.is_empty())
        .map(str::to_owned)
        .collect()
}

fn json_col(text: String) -> rusqlite::Result<Value> {
    serde_json::from_str(&text).map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(0, rusqlite::types::Type::Text, Box::new(e))
    })
}

impl Store {
    /// Opens (creating it and its directory if needed) and migrates the database.
    pub fn open(path: &Path) -> Result<Self, StoreError> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|source| StoreError::Io {
                path: dir.to_owned(),
                source,
            })?;
        }
        Store::init(Connection::open(path)?)
    }

    /// Opens an existing, up-to-date database without the right to write (read-only runs);
    /// `None` if there is none yet or it needs a migration.
    pub fn open_read_only(path: &Path) -> Result<Option<Self>, StoreError> {
        if !path.exists() {
            return Ok(None);
        }
        let conn = Connection::open_with_flags(
            path,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )?;
        let version: i64 = conn.pragma_query_value(None, "user_version", |r| r.get(0))?;
        if version != MIGRATIONS.len() as i64 {
            return Ok(None);
        }
        Ok(Some(Store { conn }))
    }

    /// An in-memory database (tests, read-only runs).
    pub fn in_memory() -> Result<Self, StoreError> {
        Store::init(Connection::open_in_memory()?)
    }

    fn init(conn: Connection) -> Result<Self, StoreError> {
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.busy_timeout(std::time::Duration::from_secs(5))?;
        let version: i64 = conn.pragma_query_value(None, "user_version", |r| r.get(0))?;
        for (i, migration) in (0i64..).zip(MIGRATIONS).skip(version as usize) {
            let tx = conn.unchecked_transaction()?;
            tx.execute_batch(migration)?;
            tx.pragma_update(None, "user_version", i + 1)?;
            tx.commit()?;
        }
        Ok(Store { conn })
    }

    /// Inserts or updates an account of the index.
    pub fn upsert_account(&self, row: &AccountRow) -> Result<(), StoreError> {
        self.conn.execute(
            "INSERT INTO accounts (name, farmer_id, farmer_name, leeks, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(name) DO UPDATE SET farmer_id = ?2, farmer_name = ?3, leeks = ?4,
                 updated_at = ?5",
            params![
                row.name,
                row.farmer_id.map(|i| i as i64),
                row.farmer_name,
                row.leeks,
                row.updated_at
            ],
        )?;
        Ok(())
    }

    /// The accounts index, by name.
    pub fn accounts(&self) -> Result<Vec<AccountRow>, StoreError> {
        let mut stmt = self.conn.prepare(
            "SELECT name, farmer_id, farmer_name, leeks, updated_at FROM accounts ORDER BY name",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(AccountRow {
                name: r.get(0)?,
                farmer_id: r.get::<_, Option<i64>>(1)?.map(|i| i as u64),
                farmer_name: r.get(2)?,
                leeks: r.get(3)?,
                updated_at: r.get(4)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Stores a new plan. Fails if the id exists.
    pub fn insert_plan(&self, row: &PlanRow) -> Result<(), StoreError> {
        self.conn.execute(
            "INSERT INTO plans (id, action, accounts, created_at, expires_at, input_hash, state,
                 body, result, executed_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            params![
                row.id,
                row.action,
                join(&row.accounts),
                row.created_at,
                row.expires_at,
                row.input_hash,
                row.state.as_str(),
                serde_json::to_string(&row.body)?,
                row.result.as_ref().map(serde_json::to_string).transpose()?,
                row.executed_at,
            ],
        )?;
        Ok(())
    }

    fn plan_from_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<PlanRow> {
        let state: String = r.get(6)?;
        Ok(PlanRow {
            id: r.get(0)?,
            action: r.get(1)?,
            accounts: split(&r.get::<_, String>(2)?),
            created_at: r.get(3)?,
            expires_at: r.get(4)?,
            input_hash: r.get(5)?,
            state: state.parse().map_err(|e: String| {
                rusqlite::Error::FromSqlConversionFailure(6, rusqlite::types::Type::Text, e.into())
            })?,
            body: json_col(r.get(7)?)?,
            result: r.get::<_, Option<String>>(8)?.map(json_col).transpose()?,
            executed_at: r.get(9)?,
        })
    }

    const PLAN_COLUMNS: &str = "id, action, accounts, created_at, expires_at, input_hash, state, \
                                body, result, executed_at";

    /// A plan by id.
    pub fn plan(&self, id: &str) -> Result<Option<PlanRow>, StoreError> {
        let sql = format!("SELECT {} FROM plans WHERE id = ?1", Self::PLAN_COLUMNS);
        Ok(self
            .conn
            .query_row(&sql, [id], Self::plan_from_row)
            .optional()?)
    }

    /// Plans, newest first; only pending ones unless `all`.
    pub fn plans(&self, all: bool) -> Result<Vec<PlanRow>, StoreError> {
        let filter = if all { "" } else { "WHERE state = 'pending'" };
        let sql = format!(
            "SELECT {} FROM plans {filter} ORDER BY created_at DESC, id",
            Self::PLAN_COLUMNS
        );
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map([], Self::plan_from_row)?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Moves a plan from `from` to `to` if it is in `from`, atomically. Returns whether it
    /// moved: this is what makes execution happen at most once.
    pub fn transition(&self, id: &str, from: PlanState, to: PlanState) -> Result<bool, StoreError> {
        let n = self.conn.execute(
            "UPDATE plans SET state = ?3 WHERE id = ?1 AND state = ?2",
            params![id, from.as_str(), to.as_str()],
        )?;
        Ok(n == 1)
    }

    /// Records a plan's execution outcome and final state.
    pub fn finish_plan(
        &self,
        id: &str,
        state: PlanState,
        result: &Value,
        at: i64,
    ) -> Result<(), StoreError> {
        self.conn.execute(
            "UPDATE plans SET state = ?2, result = ?3, executed_at = ?4 WHERE id = ?1",
            params![id, state.as_str(), serde_json::to_string(result)?, at],
        )?;
        Ok(())
    }

    /// Appends to the local log; returns the entry's sequence number.
    pub fn append_log(&self, e: &LogEntry) -> Result<i64, StoreError> {
        self.conn.execute(
            "INSERT INTO log (at, plan_id, action, accounts, event, detail, habs, crystals)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                e.at,
                e.plan_id,
                e.action,
                join(&e.accounts),
                e.event,
                serde_json::to_string(&e.detail)?,
                e.habs as i64,
                e.crystals as i64
            ],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    /// The last `limit` log entries, newest first.
    pub fn log(&self, limit: u32) -> Result<Vec<LogEntry>, StoreError> {
        let mut stmt = self.conn.prepare(
            "SELECT seq, at, plan_id, action, accounts, event, detail, habs, crystals FROM log
             ORDER BY seq DESC LIMIT ?1",
        )?;
        let rows = stmt.query_map([limit], |r| {
            Ok(LogEntry {
                seq: r.get(0)?,
                at: r.get(1)?,
                plan_id: r.get(2)?,
                action: r.get(3)?,
                accounts: split(&r.get::<_, String>(4)?),
                event: r.get(5)?,
                detail: json_col(r.get(6)?)?,
                habs: r.get::<_, i64>(7)? as u64,
                crystals: r.get::<_, i64>(8)? as u64,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Executions of an action logged since a time.
    pub fn executions_since(&self, action: &str, since: i64) -> Result<u32, StoreError> {
        Ok(self.conn.query_row(
            "SELECT COUNT(*) FROM log WHERE action = ?1 AND event = 'executed' AND at >= ?2",
            params![action, since],
            |r| r.get(0),
        )?)
    }

    /// Plans of an action executed (or failed while executing) since a time, newest first.
    pub fn plans_run_since(&self, action: &str, since: i64) -> Result<Vec<PlanRow>, StoreError> {
        let sql = format!(
            "SELECT {} FROM plans WHERE action = ?1 AND state IN ('executed', 'failed')
             AND executed_at >= ?2 ORDER BY executed_at DESC",
            Self::PLAN_COLUMNS
        );
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map(params![action, since], Self::plan_from_row)?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Records what a routine did with an item.
    pub fn add_routine_event(&self, e: &RoutineEvent) -> Result<(), StoreError> {
        self.conn.execute(
            "INSERT INTO routine_events (routine, day, item, state, plan_id, fights, at, detail)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                e.routine,
                e.day,
                e.item,
                e.state,
                e.plan_id,
                e.fights,
                e.at,
                serde_json::to_string(&e.detail)?
            ],
        )?;
        Ok(())
    }

    /// What a routine did on a day, oldest first.
    pub fn routine_events(
        &self,
        routine: &str,
        day: &str,
    ) -> Result<Vec<RoutineEvent>, StoreError> {
        let mut stmt = self.conn.prepare(
            "SELECT routine, day, item, state, plan_id, fights, at, detail FROM routine_events
             WHERE routine = ?1 AND day = ?2 ORDER BY seq",
        )?;
        let rows = stmt.query_map(params![routine, day], |r| {
            Ok(RoutineEvent {
                routine: r.get(0)?,
                day: r.get(1)?,
                item: r.get(2)?,
                state: r.get(3)?,
                plan_id: r.get(4)?,
                fights: r.get(5)?,
                at: r.get(6)?,
                detail: json_col(r.get(7)?)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Records a routine run's summary.
    pub fn add_routine_run(&self, run: &RoutineRunRow) -> Result<i64, StoreError> {
        self.conn.execute(
            "INSERT INTO routine_runs (routine, day, started_at, finished_at, summary)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                run.routine,
                run.day,
                run.started_at,
                run.finished_at,
                serde_json::to_string(&run.summary)?
            ],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    /// The last runs of a routine (every routine if `None`), newest first.
    pub fn routine_runs(
        &self,
        routine: Option<&str>,
        limit: u32,
    ) -> Result<Vec<RoutineRunRow>, StoreError> {
        let mut stmt = self.conn.prepare(
            "SELECT seq, routine, day, started_at, finished_at, summary FROM routine_runs
             WHERE ?1 IS NULL OR routine = ?1 ORDER BY seq DESC LIMIT ?2",
        )?;
        let rows = stmt.query_map(params![routine, limit], |r| {
            Ok(RoutineRunRow {
                seq: r.get(0)?,
                routine: r.get(1)?,
                day: r.get(2)?,
                started_at: r.get(3)?,
                finished_at: r.get(4)?,
                summary: json_col(r.get(5)?)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Takes a routine's run lock, atomically; a lock older than `stale_before` is taken
    /// over. Returns whether it was taken.
    pub fn lock_routine(
        &self,
        routine: &str,
        now: i64,
        stale_before: i64,
    ) -> Result<bool, StoreError> {
        self.conn.execute(
            "DELETE FROM routine_locks WHERE routine = ?1 AND since < ?2",
            params![routine, stale_before],
        )?;
        let n = self.conn.execute(
            "INSERT OR IGNORE INTO routine_locks (routine, since) VALUES (?1, ?2)",
            params![routine, now],
        )?;
        Ok(n == 1)
    }

    /// Releases a routine's run lock.
    pub fn unlock_routine(&self, routine: &str) -> Result<(), StoreError> {
        self.conn
            .execute("DELETE FROM routine_locks WHERE routine = ?1", [routine])?;
        Ok(())
    }

    /// Queues fights to fetch (ids already queued are kept as they are). Returns how many
    /// were new.
    pub fn queue_fights(&self, fights: &[(u64, String)], at: i64) -> Result<usize, StoreError> {
        let tx = self.conn.unchecked_transaction()?;
        let mut added = 0;
        {
            let mut stmt = tx.prepare(
                "INSERT OR IGNORE INTO harvest_queue (fight_id, account, queued_at) VALUES (?1, ?2, ?3)",
            )?;
            for (id, account) in fights {
                added += stmt.execute(params![*id as i64, account, at])?;
            }
        }
        tx.commit()?;
        Ok(added)
    }

    /// The queued fights, oldest id first.
    pub fn queued_fights(&self) -> Result<Vec<QueuedFight>, StoreError> {
        let mut stmt = self.conn.prepare(
            "SELECT fight_id, account, queued_at, attempts FROM harvest_queue ORDER BY fight_id",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(QueuedFight {
                fight_id: r.get::<_, i64>(0)? as u64,
                account: r.get(1)?,
                queued_at: r.get(2)?,
                attempts: r.get(3)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Removes fights from the queue (fetched, or given up).
    pub fn dequeue_fights(&self, ids: &[u64]) -> Result<(), StoreError> {
        let tx = self.conn.unchecked_transaction()?;
        {
            let mut stmt = tx.prepare("DELETE FROM harvest_queue WHERE fight_id = ?1")?;
            for id in ids {
                stmt.execute([*id as i64])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// Counts a failed fetch of a queued fight.
    pub fn fight_fetch_failed(&self, id: u64, error: &str) -> Result<(), StoreError> {
        self.conn.execute(
            "UPDATE harvest_queue SET attempts = attempts + 1, last_error = ?2 WHERE fight_id = ?1",
            params![id as i64, error],
        )?;
        Ok(())
    }

    /// Records an account's harvest.
    pub fn record_harvest(&self, account: &str, at: i64, seen: usize) -> Result<(), StoreError> {
        self.conn.execute(
            "INSERT INTO harvest_state (account, last_run, seen) VALUES (?1, ?2, ?3)
             ON CONFLICT(account) DO UPDATE SET last_run = ?2, seen = ?3",
            params![account, at, seen as i64],
        )?;
        Ok(())
    }

    /// An account's last harvest (Unix seconds).
    pub fn last_harvest(&self, account: &str) -> Result<Option<i64>, StoreError> {
        Ok(self
            .conn
            .query_row(
                "SELECT last_run FROM harvest_state WHERE account = ?1",
                [account],
                |r| r.get(0),
            )
            .optional()?)
    }

    /// Raises a re-optimisation flag. A leek with a flag still open for the same reason is
    /// left as it is; a level-up widens the open level-up flag (`from` kept, `to` raised).
    /// Returns whether something changed.
    pub fn flag_reopt(&self, f: &ReoptFlag) -> Result<bool, StoreError> {
        if f.from_level.is_some() || f.to_level.is_some() {
            let n = self.conn.execute(
                "UPDATE leek_needs_reopt SET to_level = MAX(COALESCE(to_level, 0), ?3),
                     reason = 'level ' || from_level || ' → ' || MAX(COALESCE(to_level, 0), ?3),
                     note = NULL
                 WHERE account = ?1 AND leek = ?2 AND cleared_at IS NULL
                   AND from_level IS NOT NULL",
                params![f.account, f.leek as i64, f.to_level],
            )?;
            if n > 0 {
                return Ok(true);
            }
        } else {
            let open: Option<i64> = self
                .conn
                .query_row(
                    "SELECT seq FROM leek_needs_reopt WHERE account = ?1 AND leek = ?2
                     AND reason = ?3 AND cleared_at IS NULL",
                    params![f.account, f.leek as i64, f.reason],
                    |r| r.get(0),
                )
                .optional()?;
            if open.is_some() {
                return Ok(false);
            }
        }
        self.conn.execute(
            "INSERT INTO leek_needs_reopt
                 (account, leek, leek_name, reason, from_level, to_level, at, cleared_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, NULL)",
            params![
                f.account,
                f.leek as i64,
                f.leek_name,
                f.reason,
                f.from_level,
                f.to_level,
                f.at
            ],
        )?;
        Ok(true)
    }

    /// The open re-optimisation flags (of one account, or all), oldest first.
    pub fn reopt_flags(&self, account: Option<&str>) -> Result<Vec<ReoptFlag>, StoreError> {
        let mut stmt = self.conn.prepare(
            "SELECT seq, account, leek, leek_name, reason, from_level, to_level, at, cleared_at,
                    note
             FROM leek_needs_reopt WHERE cleared_at IS NULL AND (?1 IS NULL OR account = ?1)
             ORDER BY seq",
        )?;
        let rows = stmt.query_map(params![account], |r| {
            Ok(ReoptFlag {
                seq: r.get(0)?,
                account: r.get(1)?,
                leek: r.get::<_, i64>(2)? as u64,
                leek_name: r.get(3)?,
                reason: r.get(4)?,
                from_level: r.get(5)?,
                to_level: r.get(6)?,
                at: r.get(7)?,
                cleared_at: r.get(8)?,
                note: r.get(9)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Clears a leek's open re-optimisation flags (its build was optimised again).
    pub fn clear_reopt(&self, account: &str, leek: u64, at: i64) -> Result<usize, StoreError> {
        Ok(self.conn.execute(
            "UPDATE leek_needs_reopt SET cleared_at = ?3
             WHERE account = ?1 AND leek = ?2 AND cleared_at IS NULL",
            params![account, leek as i64, at],
        )?)
    }

    /// Notes on a leek's open re-optimisation flags what the last re-optimisation found (the
    /// flags stay open). Returns how many were open.
    pub fn note_reopt(&self, account: &str, leek: u64, note: &str) -> Result<usize, StoreError> {
        Ok(self.conn.execute(
            "UPDATE leek_needs_reopt SET note = ?3
             WHERE account = ?1 AND leek = ?2 AND cleared_at IS NULL",
            params![account, leek as i64, note],
        )?)
    }

    /// Records loot (items gained or spent).
    pub fn add_loot(&self, rows: &[LootRow]) -> Result<(), StoreError> {
        let tx = self.conn.unchecked_transaction()?;
        {
            let mut stmt = tx.prepare(
                "INSERT INTO account_loot (account, source, template, quantity, at)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
            )?;
            for l in rows {
                stmt.execute(params![l.account, l.source, l.template, l.quantity, l.at])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// Loot recorded since a time (of one account, or all), oldest first.
    pub fn loot_since(
        &self,
        account: Option<&str>,
        since: i64,
    ) -> Result<Vec<LootRow>, StoreError> {
        let mut stmt = self.conn.prepare(
            "SELECT account, source, template, quantity, at FROM account_loot
             WHERE at >= ?2 AND (?1 IS NULL OR account = ?1) ORDER BY seq",
        )?;
        let rows = stmt.query_map(params![account, since], |r| {
            Ok(LootRow {
                account: r.get(0)?,
                source: r.get(1)?,
                template: r.get(2)?,
                quantity: r.get(3)?,
                at: r.get(4)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Records an AI deployment.
    pub fn record_deploy(&self, d: &DeployRow) -> Result<(), StoreError> {
        self.conn.execute(
            "INSERT INTO deploys (at, account, folder, plan_id, detail) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                d.at,
                d.account,
                d.folder,
                d.plan_id,
                serde_json::to_string(&d.detail)?
            ],
        )?;
        Ok(())
    }

    /// The last deployment of each (account, folder).
    pub fn last_deploys(&self) -> Result<Vec<DeployRow>, StoreError> {
        let mut stmt = self.conn.prepare(
            "SELECT at, account, folder, plan_id, detail FROM deploys d
             WHERE seq = (SELECT MAX(seq) FROM deploys e
                          WHERE e.account = d.account AND e.folder = d.folder)
             ORDER BY account, folder",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(DeployRow {
                at: r.get(0)?,
                account: r.get(1)?,
                folder: r.get(2)?,
                plan_id: r.get(3)?,
                detail: json_col(r.get(4)?)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn plan(id: &str) -> PlanRow {
        PlanRow {
            id: id.into(),
            action: "ai.pull".into(),
            accounts: vec!["a".into(), "b".into()],
            created_at: 100,
            expires_at: 1000,
            input_hash: "h".into(),
            state: PlanState::Pending,
            body: json!({"calls": []}),
            result: None,
            executed_at: None,
        }
    }

    #[test]
    fn plans_transition_once() {
        let s = Store::in_memory().unwrap();
        s.insert_plan(&plan("p1")).unwrap();
        assert!(s.insert_plan(&plan("p1")).is_err());
        assert_eq!(s.plans(false).unwrap().len(), 1);
        assert!(
            s.transition("p1", PlanState::Pending, PlanState::Executing)
                .unwrap()
        );
        assert!(
            !s.transition("p1", PlanState::Pending, PlanState::Executing)
                .unwrap()
        );
        s.finish_plan("p1", PlanState::Executed, &json!({"ok": 1}), 200)
            .unwrap();
        let p = s.plan("p1").unwrap().unwrap();
        assert_eq!(p.state, PlanState::Executed);
        assert_eq!(p.accounts, ["a", "b"]);
        assert_eq!(p.result, Some(json!({"ok": 1})));
        assert!(s.plans(false).unwrap().is_empty());
        assert_eq!(s.plans(true).unwrap().len(), 1);
        assert!(s.plan("nope").unwrap().is_none());
    }

    #[test]
    fn log_counts_executions() {
        let s = Store::in_memory().unwrap();
        for (at, event) in [(10, "executed"), (20, "planned"), (30, "executed")] {
            s.append_log(&LogEntry {
                seq: 0,
                at,
                plan_id: Some("p".into()),
                action: "ai.pull".into(),
                accounts: vec!["a".into()],
                event: event.into(),
                detail: json!({}),
                habs: 0,
                crystals: 0,
            })
            .unwrap();
        }
        assert_eq!(s.executions_since("ai.pull", 0).unwrap(), 2);
        assert_eq!(s.executions_since("ai.pull", 15).unwrap(), 1);
        assert_eq!(s.log(2).unwrap()[0].at, 30);
    }

    #[test]
    fn routine_events_runs_and_locks() {
        let s = Store::in_memory().unwrap();
        for (item, state, fights) in [
            ("0:a", "executed", 3),
            ("0:a", "executed", 2),
            ("1:a", "pending", 0),
        ] {
            s.add_routine_event(&RoutineEvent {
                routine: "daily".into(),
                day: "2027-01-01".into(),
                item: item.into(),
                state: state.into(),
                plan_id: Some("p".into()),
                fights,
                at: 5,
                detail: json!({}),
            })
            .unwrap();
        }
        let events = s.routine_events("daily", "2027-01-01").unwrap();
        assert_eq!(events.len(), 3);
        assert_eq!(events.iter().map(|e| e.fights).sum::<u32>(), 5);
        assert!(s.routine_events("daily", "2027-01-02").unwrap().is_empty());
        assert!(s.lock_routine("daily", 100, 0).unwrap());
        assert!(!s.lock_routine("daily", 101, 0).unwrap());
        // A stale lock is taken over.
        assert!(s.lock_routine("daily", 5000, 200).unwrap());
        s.unlock_routine("daily").unwrap();
        assert!(s.lock_routine("daily", 5001, 0).unwrap());
        s.add_routine_run(&RoutineRunRow {
            seq: 0,
            routine: "daily".into(),
            day: "2027-01-01".into(),
            started_at: 1,
            finished_at: 2,
            summary: json!({"ok": true}),
        })
        .unwrap();
        assert_eq!(s.routine_runs(Some("daily"), 5).unwrap().len(), 1);
        assert_eq!(s.routine_runs(None, 5).unwrap().len(), 1);
        assert!(s.routine_runs(Some("other"), 5).unwrap().is_empty());
    }

    #[test]
    fn reopt_flags_and_loot() {
        let s = Store::in_memory().unwrap();
        let level = |to: u16, at: i64| ReoptFlag {
            seq: 0,
            account: "a".into(),
            leek: 7,
            leek_name: "L".into(),
            reason: format!("level 10 → {to}"),
            from_level: Some(10),
            to_level: Some(to),
            at,
            cleared_at: None,
            note: None,
        };
        assert!(s.flag_reopt(&level(11, 1)).unwrap());
        // A second level-up widens the open flag.
        assert!(s.flag_reopt(&level(12, 2)).unwrap());
        let open = s.reopt_flags(Some("a")).unwrap();
        assert_eq!(open.len(), 1);
        assert_eq!(open[0].to_level, Some(12));
        assert_eq!(open[0].reason, "level 10 → 12");
        // A note stays on the open flag until a new level-up widens it.
        assert_eq!(s.note_reopt("a", 7, "no improvement").unwrap(), 1);
        assert_eq!(
            s.reopt_flags(None).unwrap()[0].note.as_deref(),
            Some("no improvement")
        );
        assert!(s.flag_reopt(&level(12, 2)).unwrap());
        assert_eq!(s.reopt_flags(None).unwrap()[0].note, None);
        let item = ReoptFlag {
            reason: "new item magnum".into(),
            from_level: None,
            to_level: None,
            ..level(0, 3)
        };
        assert!(s.flag_reopt(&item).unwrap());
        assert!(!s.flag_reopt(&item).unwrap());
        assert_eq!(s.reopt_flags(None).unwrap().len(), 2);
        assert!(s.reopt_flags(Some("b")).unwrap().is_empty());
        assert_eq!(s.clear_reopt("a", 7, 9).unwrap(), 2);
        assert!(s.reopt_flags(None).unwrap().is_empty());
        assert!(s.flag_reopt(&level(13, 10)).unwrap());
        assert_eq!(s.reopt_flags(None).unwrap()[0].to_level, Some(13));
        s.add_loot(&[LootRow {
            account: "a".into(),
            source: "fight:5".into(),
            template: 100,
            quantity: 2,
            at: 50,
        }])
        .unwrap();
        assert_eq!(s.loot_since(Some("a"), 40).unwrap().len(), 1);
        assert!(s.loot_since(Some("a"), 60).unwrap().is_empty());
    }

    #[test]
    fn harvest_queue() {
        let s = Store::in_memory().unwrap();
        let n = s
            .queue_fights(&[(5, "a".into()), (3, "a".into()), (5, "b".into())], 10)
            .unwrap();
        assert_eq!(n, 2);
        s.fight_fetch_failed(3, "boom").unwrap();
        let q = s.queued_fights().unwrap();
        assert_eq!(q.iter().map(|f| f.fight_id).collect::<Vec<_>>(), [3, 5]);
        assert_eq!((q[0].attempts, q[1].account.as_str()), (1, "a"));
        s.dequeue_fights(&[3]).unwrap();
        assert_eq!(s.queued_fights().unwrap().len(), 1);
        assert_eq!(s.last_harvest("a").unwrap(), None);
        s.record_harvest("a", 77, 4).unwrap();
        s.record_harvest("a", 78, 5).unwrap();
        assert_eq!(s.last_harvest("a").unwrap(), Some(78));
    }

    #[test]
    fn plans_run_since() {
        let s = Store::in_memory().unwrap();
        s.insert_plan(&plan("p1")).unwrap();
        s.insert_plan(&plan("p2")).unwrap();
        s.finish_plan("p1", PlanState::Executed, &json!({}), 50)
            .unwrap();
        s.finish_plan("p2", PlanState::Failed, &json!({}), 10)
            .unwrap();
        assert_eq!(s.plans_run_since("ai.pull", 0).unwrap().len(), 2);
        assert_eq!(s.plans_run_since("ai.pull", 20).unwrap()[0].id, "p1");
        assert!(s.plans_run_since("other", 0).unwrap().is_empty());
    }

    #[test]
    fn accounts_and_deploys() {
        let dir = tempfile::tempdir().unwrap();
        let s = Store::open(&dir.path().join("x/m.sqlite")).unwrap();
        let mut row = AccountRow {
            name: "a".into(),
            farmer_id: Some(5),
            farmer_name: Some("A".into()),
            leeks: 4,
            updated_at: 1,
        };
        s.upsert_account(&row).unwrap();
        row.leeks = 3;
        s.upsert_account(&row).unwrap();
        assert_eq!(s.accounts().unwrap(), vec![row]);
        for at in [1, 2] {
            s.record_deploy(&DeployRow {
                at,
                account: "a".into(),
                folder: "v".into(),
                plan_id: None,
                detail: json!({}),
            })
            .unwrap();
        }
        let d = s.last_deploys().unwrap();
        assert_eq!((d.len(), d[0].at), (1, 2));
        drop(s);
        // Reopening keeps the data and does not re-run migrations.
        let s = Store::open(&dir.path().join("x/m.sqlite")).unwrap();
        assert_eq!(s.accounts().unwrap().len(), 1);
        drop(s);
        let ro = Store::open_read_only(&dir.path().join("x/m.sqlite"))
            .unwrap()
            .unwrap();
        assert_eq!(ro.accounts().unwrap().len(), 1);
        assert!(
            ro.append_log(&LogEntry {
                seq: 0,
                at: 0,
                plan_id: None,
                action: "x".into(),
                accounts: vec![],
                event: "x".into(),
                detail: json!({}),
                habs: 0,
                crystals: 0,
            })
            .is_err()
        );
        assert!(
            Store::open_read_only(&dir.path().join("none.sqlite"))
                .unwrap()
                .is_none()
        );
    }
}
