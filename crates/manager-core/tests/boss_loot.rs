//! Boss fights, the stop on level-up, loot and re-optimisation flags, reserves and team
//! shares, against the mock site. Nothing here talks to leekwars.com.

mod common;

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use common::*;
use manager_core::routine::{ItemState, RunOptions};
use manager_core::secrets::SecretStore;
use manager_core::{
    Boss, BossLeek, BossPredictor, Error, Evidence, FightTarget, LeekOptimizer, Manager,
    OpponentPolicy, OptimizeTier, Pacing, Paths, PlanState, ProposedChange, ReoptContext,
    Reoptimized, Request, Token, TypeEvidence,
};
use serde_json::{Value, json};
use wiremock::matchers::path_regex;
use wiremock::{Mock, Request as WireRequest, Respond, ResponseTemplate};

/// Dropped by every fight (a resource) and, after the first fight, a broadsword (weapon
/// 108, level 30) in the inventory.
const DROP: i32 = 206;
const WEAPON: i32 = 108;

#[derive(Default)]
struct SiteState {
    /// Sprout's level.
    level: u16,
    /// Fights started.
    started: u32,
    /// Sprout levels up in this fight (1-based), if any.
    level_up_at: Option<u32>,
    /// Garden fights left.
    fights: i64,
    /// Started boss fights' bodies.
    boss_starts: Vec<String>,
}

/// A site whose fights drop items and may level Sprout up. Solo fight starts answer their
/// fight id; boss fight starts answer nothing (the fight is found in the farmer's history).
#[derive(Clone)]
struct Site(Arc<Mutex<SiteState>>);

impl Site {
    fn farmer(&self) -> Value {
        let g = self.0.lock().unwrap();
        let mut f = farmer_json(7, 1_000_000);
        f["farmer"]["leeks"]["11"]["level"] = json!(g.level);
        if g.started > 0 {
            f["farmer"]["weapons"]
                .as_array_mut()
                .unwrap()
                .push(json!({"id": 600, "template": WEAPON, "quantity": 1}));
            f["farmer"]["resources"] =
                json!([{"id": 601, "template": DROP, "quantity": 2 * g.started}]);
        }
        f["farmer"]["fight_history"] = json!(
            (1..=g.started)
                .map(
                    |i| json!({"id": 9000 + i, "type": if g.boss_starts.is_empty() { 0 } else { 4 },
                                "status": 2})
                )
                .collect::<Vec<_>>()
        );
        f
    }
}

impl Respond for Site {
    fn respond(&self, request: &WireRequest) -> ResponseTemplate {
        let path = request.url.path().to_owned();
        let ok = |v: Value| ResponseTemplate::new(200).set_body_json(v);
        if path == "/api/farmer/get-from-token" {
            return ok(self.farmer());
        }
        let mut g = self.0.lock().unwrap();
        match path.as_str() {
            "/api/garden/get" => ok(json!({"garden": {
                "fights": g.fights, "max_fights": 100, "farmer_enabled": false,
                "team_enabled": true,
                "my_compositions": [{"id": 31, "name": "Squad", "team_name": "Team",
                                     "fights": 4, "talent": 900, "level": 10}],
                "team_fights": 4, "max_team_fights": 10, "battle_royale_fights": 0,
                "max_battle_royale_fights": 0, "battle_royale_enabled": false,
                "tournaments": {"farmer": false, "leeks": [], "compositions": []}}})),
            "/api/boss/get-all" => ok(json!({"bosses": [
                {"id": 1, "name": "nasu_samurai", "level": 100, "weapon": 408, "hat": null},
                {"id": 2, "name": "fennel_king", "level": 200, "weapon": 409, "hat": 5}]})),
            p if p.starts_with("/api/garden/get-leek-opponents/") => ok(json!({"opponents": [
                {"id": 201, "name": "Small", "level": 50, "talent": 100}]})),
            p if p.starts_with("/api/garden/start-") => {
                g.started += 1;
                g.fights -= 1;
                if g.level_up_at == Some(g.started) {
                    g.level += 1;
                }
                if p.contains("boss") {
                    g.boss_starts
                        .push(String::from_utf8_lossy(&request.body).into_owned());
                    return ok(json!({}));
                }
                ok(json!({"fight": 9000 + g.started}))
            }
            p if p.starts_with("/api/fight/get/") => {
                let id: u32 = p.rsplit('/').next().unwrap().parse().unwrap();
                ok(json!({"id": id, "status": 2, "winner": 1, "report": {
                    "leeks1": [{"id": LEEK, "level": g.level, "resources": {DROP.to_string(): 2}}],
                    "leeks2": [{"id": -1, "mob": true, "resources": {}}]}}))
            }
            _ => ResponseTemplate::new(404),
        }
    }
}

async fn site(e: &Env, level_up_at: Option<u32>) -> Site {
    let s = Site(Arc::new(Mutex::new(SiteState {
        level: LEVEL,
        level_up_at,
        fights: 20,
        ..SiteState::default()
    })));
    Mock::given(path_regex(
        r"^/api/(farmer/get-from-token|garden/get|boss/get-all|garden/get-leek-opponents/\d+|fight/get/\d+|garden/start-[a-z-]+)$",
    ))
    .respond_with(s.clone())
    .with_priority(1)
    .mount(&e.server)
    .await;
    s
}

fn solo(count: u32, pacing: Pacing) -> Request {
    Request::GardenFight {
        account: "alpha".into(),
        target: FightTarget::Solo { leek: LEEK },
        count,
        policy: OpponentPolicy::Weakest,
        pacing,
        stop_on_level_up: true,
    }
}

fn manager(e: &Env, extra: &str, boss: Option<Arc<dyn BossPredictor>>) -> Manager {
    manager_with(e, extra, boss, None)
}

fn manager_with(
    e: &Env,
    extra: &str,
    boss: Option<Arc<dyn BossPredictor>>,
    optimizer: Option<Arc<dyn LeekOptimizer>>,
) -> Manager {
    let mut b = Manager::builder(Paths::under(e.dir.path()))
        .config(config(&e.server, extra))
        .environment(false)
        .token("alpha", Token::new("key-alpha"))
        .secrets(Arc::clone(&e.secrets) as Arc<dyn SecretStore>)
        .clock(Arc::clone(&e.clock) as Arc<dyn manager_core::clock::Clock>)
        .busy_retry(Duration::from_millis(5))
        .fight_poll(Duration::from_millis(1));
    if let Some(p) = boss {
        b = b.boss_predictor(p);
    }
    if let Some(o) = optimizer {
        b = b.optimizer(o);
    }
    b.build().unwrap()
}

#[tokio::test]
async fn a_level_up_stops_the_fights_and_flags_the_leek() {
    let e = env("").await;
    let s = site(&e, Some(1)).await;
    let plan = e.manager.plan(solo(3, Pacing::Wait)).await.unwrap();
    let outcome = e.manager.confirm(&plan.id).await.unwrap();
    // Not a failure: the plan stopped on purpose after the first fight.
    assert_eq!(outcome.state, PlanState::Executed, "{outcome:?}");
    assert_eq!(outcome.results.len(), 1);
    assert_eq!(
        outcome.stopped.as_deref(),
        Some("Sprout 50 → 51: fights stopped")
    );
    let r = &outcome.results[0].response;
    assert_eq!(r["level_ups"][0]["to"], 51);
    assert_eq!(r["loot"][DROP.to_string()], 2);
    assert_eq!(s.0.lock().unwrap().started, 1);
    // The plan's loot: the drops and a weapon Sprout can use, which flags it too.
    assert!(
        outcome
            .loot
            .iter()
            .any(|l| l.template == DROP && l.quantity == 2)
    );
    assert_eq!(outcome.unlocks.len(), 1);
    assert!(outcome.unlocks[0].reason.starts_with("new item"));
    let flags = e.manager.reopt_flags(Some("alpha")).unwrap();
    assert_eq!(flags.len(), 2, "{flags:?}");
    assert_eq!(
        (flags[0].from_level, flags[0].to_level),
        (Some(50), Some(51))
    );
    let d = e.manager.daily_status("alpha").await.unwrap();
    assert_eq!(d.reopt[0].reason, "level 50 → 51");
    assert_eq!(
        (d.drops_today[0].template, d.drops_today[0].quantity),
        (DROP, 2)
    );
    assert!(
        d.loot_today
            .iter()
            .any(|l| l.template == WEAPON && l.quantity == 1)
    );
    // Fast pacing does not follow the fights: no stop.
    let plan = e.manager.plan(solo(2, Pacing::Fast)).await.unwrap();
    let outcome = e.manager.confirm(&plan.id).await.unwrap();
    assert_eq!(outcome.results.len(), 2);
    assert!(outcome.stopped.is_none());
}

#[tokio::test]
async fn a_routine_reports_level_ups_loot_and_unlocks() {
    let extra = r#"
        [[preapproved]]
        name = "fights"
        action = "garden.fight"
        accounts = ["alpha"]
        max_fights = 100
        [[routine]]
        name = "daily"
        steps = [
            { action = "garden.fight", accounts = ["alpha"], behavior = "equalize", fights = 4 },
            { action = "garden.fight", accounts = ["alpha"], target = "farmer", fights = 2 },
            { action = "loadout.optimize", accounts = ["alpha"] },
        ]
    "#;
    let e = env(extra).await;
    let s = site(&e, Some(2)).await;
    let m = manager(&e, extra, None);
    let report = m.run_routine("daily", RunOptions::default()).await.unwrap();
    // Two of the four fights: Sprout levelled up in the second.
    assert_eq!(s.0.lock().unwrap().started, 2);
    let item = &report.steps[0].items[0];
    assert_eq!(item.state, ItemState::Executed, "{item:?}");
    assert_eq!(item.fights, 2);
    assert!(
        item.message
            .as_deref()
            .unwrap()
            .contains("Sprout 50 → 51: fights stopped"),
        "{item:?}"
    );
    assert_eq!(report.level_ups.len(), 1);
    assert_eq!(report.level_ups[0].to, 51);
    // The loot over the run: the dropped resource and the new weapon, which Sprout (level
    // 51) can use: it is flagged for it too.
    assert!(
        report
            .loot
            .iter()
            .any(|l| l.template == DROP && l.quantity == 4)
    );
    assert!(
        report
            .loot
            .iter()
            .any(|l| l.template == WEAPON && l.quantity == 1)
    );
    assert_eq!(report.unlocks.len(), 1, "{:?}", report.unlocks);
    assert!(report.unlocks[0].reason.starts_with("new item"));
    // No planner installed: a clear refusal, the flags are kept.
    let opt = &report.steps[2].items[0];
    assert_eq!(opt.state, ItemState::Refused);
    assert!(
        opt.message
            .as_deref()
            .unwrap()
            .contains("no planner installed")
    );
    assert_eq!(m.reopt_flags(Some("alpha")).unwrap().len(), 2);
    assert!(report.ok());
}

/// The files `ai/read-many` answers: the AI the leek runs.
async fn mount_ai(e: &Env) {
    Mock::given(path_regex(r"^/api/ai/read-many$"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"files": [
            {"path": "verdant/main.ls", "code": PILOT},
            {"path": "verdant/old.ls", "code": PILOT}
        ], "skipped": [], "remaining": []})))
        .mount(&e.server)
        .await;
}

/// A tiny pilot: equip the first weapon, walk to the nearest enemy, shoot.
const PILOT: &str = r#"
var e = getNearestEnemy();
var ws = getWeapons();
if (count(ws) > 0) { setWeapon(ws[0]); }
moveToward(e);
while (useWeapon(e) == USE_SUCCESS) {}
"#;

/// A planner answering what it is given, counting its calls and checking the context.
#[derive(Debug)]
struct Fake {
    answer: Reoptimized,
    calls: AtomicUsize,
}

impl Fake {
    fn new(change: Option<ProposedChange>, validated: bool) -> Arc<Self> {
        Arc::new(Fake {
            answer: Reoptimized {
                change,
                evidence: Evidence {
                    planner: "fake".into(),
                    proposal: "spend:life".into(),
                    tier: "spend".into(),
                    validated,
                    results: vec![TypeEvidence {
                        kind: "solo".into(),
                        phase: "validation".into(),
                        elo: 42.0,
                        low: 12.5,
                        high: 71.5,
                        pairs: 64,
                        verdict: Some("stronger".into()),
                    }],
                    fights: 512,
                    seconds: 3,
                    pools: vec!["solo: 8 builds".into()],
                    notes: Vec::new(),
                },
                proposals: Vec::new(),
            },
            calls: AtomicUsize::new(0),
        })
    }
}

impl LeekOptimizer for Fake {
    fn name(&self) -> &str {
        "fake"
    }
    fn reoptimize(
        &self,
        ctx: &ReoptContext,
        _game: &leekwars_data::GameData,
    ) -> Result<Reoptimized, String> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        assert_eq!(ctx.leek, LEEK);
        assert!(ctx.inventory.get("items").is_some());
        // One leek, no team: solo only; the AI it runs, read from the account.
        assert_eq!(ctx.fights.len(), 1);
        assert_eq!(ctx.fights[0].kind, "solo");
        let ai = ctx.ai.as_ref().expect("the pilot");
        assert_eq!(ai.path, "verdant/old.ls");
        assert_eq!(ai.files.len(), 2);
        assert_eq!(ctx.tier, OptimizeTier::Spend);
        Ok(self.answer.clone())
    }
}

fn opt_routine() -> &'static str {
    r#"
        [[routine]]
        name = "opt"
        steps = [{ action = "loadout.optimize", accounts = ["alpha"] }]
    "#
}

/// A level-up and a new weapon: Sprout gets two flags.
async fn flagged_env(extra: &str) -> Env {
    let e = env(extra).await;
    let _s = site(&e, Some(1)).await;
    mount_ai(&e).await;
    let plan = e.manager.plan(solo(1, Pacing::Wait)).await.unwrap();
    e.manager.confirm(&plan.id).await.unwrap();
    assert_eq!(e.manager.reopt_flags(None).unwrap().len(), 2);
    e
}

#[tokio::test]
async fn without_an_improvement_the_flags_stay_with_a_note() {
    let e = flagged_env(opt_routine()).await;
    let fake = Fake::new(None, false);
    let m = manager_with(
        &e,
        opt_routine(),
        None,
        Some(Arc::clone(&fake) as Arc<dyn LeekOptimizer>),
    );
    // A dry run asks the planner but writes nothing.
    let dry = m
        .run_routine(
            "opt",
            RunOptions {
                dry_run: true,
                ..RunOptions::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(dry.steps[0].items[0].state, ItemState::Nothing);
    assert!(
        m.reopt_flags(None)
            .unwrap()
            .iter()
            .all(|f| f.note.is_none())
    );
    let report = m.run_routine("opt", RunOptions::default()).await.unwrap();
    let item = &report.steps[0].items[0];
    assert_eq!(item.state, ItemState::Nothing);
    assert!(
        item.message
            .as_deref()
            .unwrap()
            .contains("no change beats the worn build"),
        "{item:?}"
    );
    let flags = m.reopt_flags(None).unwrap();
    assert_eq!(flags.len(), 2);
    assert!(flags.iter().all(|f| f.note.is_some()));
    let daily = m.daily_status("alpha").await.unwrap();
    assert!(daily.reopt[0].note.as_deref().unwrap().contains("examined"));
    // The next run does not play it again.
    assert_eq!(fake.calls.load(Ordering::SeqCst), 2);
    let again = m.run_routine("opt", RunOptions::default()).await.unwrap();
    assert!(
        again.steps[0].items[0]
            .message
            .as_deref()
            .unwrap()
            .starts_with("already examined")
    );
    assert_eq!(fake.calls.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn a_proposal_becomes_a_plan_with_its_evidence_and_clears_the_flags() {
    let e = flagged_env(opt_routine()).await;
    expect_post(&e.server, "leek/spend-capital", 1).await;
    let fake = Fake::new(
        Some(ProposedChange::Capital {
            stat: "life".into(),
        }),
        true,
    );
    let m = manager_with(
        &e,
        opt_routine(),
        None,
        Some(Arc::clone(&fake) as Arc<dyn LeekOptimizer>),
    );
    let report = m.run_routine("opt", RunOptions::default()).await.unwrap();
    let item = &report.steps[0].items[0];
    assert_eq!(item.state, ItemState::Pending, "{item:?}");
    let plan = m.plan_by_id(item.plan_id.as_deref().unwrap()).unwrap();
    assert_eq!(plan.action, "leek.capital");
    let kinds: Vec<&str> = plan.risks.iter().map(|r| r.kind.as_str()).collect();
    assert!(kinds.contains(&"validated"), "{kinds:?}");
    let elo = plan.risks.iter().find(|r| r.kind == "elo").unwrap();
    assert_eq!(
        elo.message,
        "solo: +42 Elo [+12, +72] over 64 pairs (validation, stronger)"
    );
    // A second run the same day reuses the pending plan without playing again.
    m.run_routine("opt", RunOptions::default()).await.unwrap();
    assert_eq!(fake.calls.load(Ordering::SeqCst), 1);
    let outcome = m.confirm(&plan.id).await.unwrap();
    assert_eq!(outcome.state, PlanState::Executed);
    assert!(m.reopt_flags(None).unwrap().is_empty());
}

/// Planning a build needs the lab's rules (feature `lab`).
#[cfg(feature = "lab")]
#[tokio::test]
async fn optimize_leek_plans_a_build_or_shows_it_in_a_dry_run() {
    let e = flagged_env("").await;
    let build = r#"
        name = "starter"
        level = 50
        weapons = ["weapon_pistol"]
        [capital]
        strength = 20
    "#;
    let fake = Fake::new(
        Some(ProposedChange::Build {
            build_name: "Sprout spend:strength+items L50".into(),
            build: build.into(),
        }),
        false,
    );
    let m = manager_with(
        &e,
        "",
        None,
        Some(Arc::clone(&fake) as Arc<dyn LeekOptimizer>),
    );
    let o = m.optimize_leek("alpha", LEEK, None, true).await.unwrap();
    assert_eq!(o.reasons.len(), 2);
    let s = o.submitted.unwrap();
    assert!(!s.plan.saved);
    assert_eq!(s.plan.action, "loadout.apply");
    assert!(matches!(
        &s.plan.request,
        Request::LoadoutApply { evidence: Some(ev), .. } if ev.fights == 512
    ));
    assert!(s.plan.risks.iter().any(|r| r.kind == "unvalidated"));
    assert!(m.plans(false).unwrap().is_empty());
    // Not a dry run: a pending plan.
    let o = m.optimize_leek("alpha", LEEK, None, false).await.unwrap();
    assert!(o.submitted.unwrap().plan.saved);
    assert_eq!(m.plans(false).unwrap().len(), 1);
    // Without a planner: refused.
    let bare = manager(&e, "", None);
    assert!(matches!(
        bare.optimize_leek("alpha", LEEK, None, true).await,
        Err(Error::Refused(_))
    ));
}

/// The lab's planner itself, on the public fixtures: a level-50 leek wearing nothing, a free
/// pistol, opponents from a suite file (no ledger), the AI read from the account.
#[cfg(feature = "lab")]
#[tokio::test(flavor = "multi_thread")]
async fn the_lab_planner_proposes_a_plan_on_public_fixtures() {
    let suites = tempfile::tempdir().unwrap();
    let mut suite = String::from(
        "name = \"fixture-solo\"\nfight_type = \"solo\"\nmax_turns = 64\nseed = 5\npairing = \"random\"\n",
    );
    for (i, life) in [400, 500, 600].iter().enumerate() {
        suite.push_str(&format!(
            "\n[[builds]]\nname = \"b{i}\"\nlevel = {}\nlife = {life}\ntp = 10\nmp = 3\nstrength = 60\nweapons = [37]\n",
            48 + i
        ));
    }
    std::fs::write(suites.path().join("solo.toml"), suite).unwrap();
    let extra = format!(
        r#"
        [optimize]
        screening_pairs = 4
        validation_pairs = 8
        mode = "interpreter"
        threads = 2
        timeout = 300
        pools = "corpus"
        suites_dir = "{}"
        "#,
        suites.path().display()
    );
    let e = flagged_env(&extra).await;
    let m = Manager::builder(Paths::under(e.dir.path()))
        .config(config(&e.server, &extra))
        .environment(false)
        .token("alpha", Token::new("key-alpha"))
        .secrets(Arc::clone(&e.secrets) as Arc<dyn SecretStore>)
        .clock(Arc::clone(&e.clock) as Arc<dyn manager_core::clock::Clock>)
        .lab_optimizer()
        .build()
        .unwrap();
    let o = m.optimize_leek("alpha", LEEK, None, true).await.unwrap();
    let ev = &o.answer.evidence;
    assert!(ev.fights > 0, "{o:?}");
    assert!(ev.pools[0].contains("suite files"), "{:?}", ev.pools);
    assert!(!o.answer.proposals.is_empty());
    // Every proposal is a spend-tier change (the default tier).
    assert!(o.answer.proposals.iter().all(|p| p.tier == "spend"));
    // Equipping the free pistol beats a leek with no weapon.
    let best = &o.answer.proposals[0];
    assert!(best.label.ends_with("+items"), "{:?}", o.answer.proposals);
    let s = o.submitted.expect("a plan");
    assert_eq!(s.plan.action, "loadout.apply");
    assert!(
        s.plan.risks.iter().any(|r| r.kind == "validated"),
        "{:?}",
        s.plan.risks
    );
    // Without any pool: screened against its own build only, never validated.
    let none = extra.replace("pools = \"corpus\"", "pools = \"none\"");
    let m = Manager::builder(Paths::under(e.dir.path()))
        .config(config(&e.server, &none))
        .environment(false)
        .token("alpha", Token::new("key-alpha"))
        .secrets(Arc::clone(&e.secrets) as Arc<dyn SecretStore>)
        .clock(Arc::clone(&e.clock) as Arc<dyn manager_core::clock::Clock>)
        .lab_optimizer()
        .build()
        .unwrap();
    let o = m.optimize_leek("alpha", LEEK, None, true).await.unwrap();
    assert!(
        o.answer
            .evidence
            .notes
            .iter()
            .any(|n| n.contains("no opponent pool")),
        "{:?}",
        o.answer.evidence
    );
    assert!(!o.answer.evidence.validated);
}

#[tokio::test]
async fn boss_fights_need_good_odds() {
    let e = env("").await;
    let s = site(&e, None).await;
    let boss_with = |participants: Vec<u64>, min_win: u32| Request::GardenBoss {
        account: "alpha".into(),
        boss: 1,
        participants,
        count: 1,
        min_win,
        pacing: Pacing::Wait,
        stop_on_level_up: true,
    };
    let boss = |min_win: u32| boss_with(vec![LEEK], min_win);
    // No recorded boss fight: 1/2, below the 80 % asked.
    let err = e.manager.plan(boss(800)).await.unwrap_err();
    assert!(
        matches!(&err, Error::Refused(m) if m.contains("estimated 50 %")),
        "{err:?}"
    );
    assert!(matches!(
        e.manager.plan(boss_with(vec![999], 0)).await,
        Err(Error::UnknownLeek { .. })
    ));
    // Asked anyway (min 0): the plan says the odds.
    let plan = e.manager.plan(boss(0)).await.unwrap();
    assert_eq!(plan.title, "Start 1 boss fight against nasu_samurai");
    assert_eq!(plan.cost.fights, 1);
    let win = plan.risks.iter().find(|r| r.kind == "win").unwrap();
    assert_eq!(win.probability, Some(0.5));
    let outcome = e.manager.confirm(&plan.id).await.unwrap();
    assert_eq!(outcome.state, PlanState::Executed, "{outcome:?}");
    assert_eq!(
        s.0.lock().unwrap().boss_starts,
        [format!("boss_id=1&participants=%5B{LEEK}%5D")]
    );
    // The start named no fight: it was found in the history and followed.
    let r = &outcome.results[0].response;
    assert_eq!(r["fight"], 9001);
    assert_eq!(r["generated"]["winner"], 1);
    // That win is evidence now: (1 + 1) / (1 + 2).
    let o = e.manager.boss_options("alpha", &[], &[]).await.unwrap();
    assert_eq!(o.records, 1);
    let nasu = o.choices.iter().find(|c| c.boss.id == 1).unwrap();
    assert!(
        (nasu.estimate.probability - 2.0 / 3.0).abs() < 1e-9,
        "{nasu:?}"
    );
    assert_eq!(nasu.participants[0].id, LEEK);
}

#[derive(Debug)]
struct Confident;

impl BossPredictor for Confident {
    fn name(&self) -> &str {
        "confident"
    }
    fn win_probability(&self, _: &str, boss: &Boss, leeks: &[BossLeek]) -> Option<f64> {
        assert!(!leeks.is_empty());
        Some(if boss.id == 1 { 0.95 } else { 0.4 })
    }
}

#[tokio::test]
async fn a_boss_step_starts_the_best_fight_it_expects_to_win() {
    let extra = r#"
        [[preapproved]]
        name = "bosses"
        action = "garden.boss"
        accounts = ["alpha"]
        max_fights = 10
        [[routine]]
        name = "boss"
        steps = [{ action = "garden.boss", accounts = ["alpha"], min_win = "90%" }]
        [[routine]]
        name = "picky"
        steps = [{ action = "garden.boss", accounts = ["alpha"], bosses = ["fennel_king"] }]
    "#;
    let e = env(extra).await;
    let s = site(&e, None).await;
    // Without a predictor nothing reaches 90 %: nothing to do, the estimates said.
    let report = e
        .manager
        .run_routine("boss", RunOptions::default())
        .await
        .unwrap();
    let item = &report.steps[0].items[0];
    assert_eq!(item.state, ItemState::Nothing);
    assert!(
        item.message
            .as_deref()
            .unwrap()
            .contains("no boss reaches 90 %")
    );
    let m = manager(&e, extra, Some(Arc::new(Confident)));
    let report = m
        .run_routine(
            "boss",
            RunOptions {
                force: true,
                ..RunOptions::default()
            },
        )
        .await
        .unwrap();
    let item = &report.steps[0].items[0];
    assert_eq!(item.state, ItemState::Executed, "{item:?}");
    assert!(item.title.contains("nasu_samurai"), "{item:?}");
    assert_eq!(s.0.lock().unwrap().boss_starts.len(), 1);
    // Once a day: done.
    let again = m.run_routine("boss", RunOptions::default()).await.unwrap();
    assert_eq!(again.steps[0].items[0].state, ItemState::Done);
    // Fennel only: 40 %, below the default 80 %.
    let picky = m.run_routine("picky", RunOptions::default()).await.unwrap();
    assert_eq!(picky.steps[0].items[0].state, ItemState::Nothing);
    assert_eq!(s.0.lock().unwrap().boss_starts.len(), 1);
}

#[tokio::test]
async fn reserves_and_team_shares_show_in_the_distribution() {
    let extra = r#"
        [[routine]]
        name = "share"
        steps = [
            { action = "garden.fight", accounts = ["alpha"], behavior = "solo_balanced",
              keep = 1, keep_for = { br = 1, boss = 3 }, team = true, team_share = "50%" },
        ]
    "#;
    let e = env(extra).await;
    let _s = site(&e, None).await;
    let report = e
        .manager
        .run_routine(
            "share",
            RunOptions {
                dry_run: true,
                ..RunOptions::default()
            },
        )
        .await
        .unwrap();
    let d = &report.steps[0].distributions[0];
    assert_eq!((d.fights_left, d.keep, d.reserved), (20, 1, 4));
    let solo = d.shares.iter().find(|s| s.kind == "solo").unwrap();
    assert_eq!(solo.fights, 15);
    let team = d.shares.iter().find(|s| s.kind == "team").unwrap();
    assert_eq!(team.fights, 2);
    let note = d.note.as_deref().unwrap();
    assert!(note.contains("battle royale 1, boss 3"), "{note}");
    assert!(note.contains("team Squad: 50% of 4"), "{note}");
    // Contradictions are refused before running.
    let bad = r#"
        [[routine]]
        name = "bad"
        steps = [
            { action = "garden.fight", team_share = 2 },
            { action = "garden.boss", min_win = 3, team = true },
            { action = "garden.fight", pacing = "fast", stop_on_level_up = true },
        ]
    "#;
    let e2 = env(bad).await;
    let info = e2.manager.routines().unwrap();
    let problems = &info[0].problems;
    assert_eq!(problems.len(), 4, "{problems:?}");
    assert!(
        e2.manager
            .run_routine("bad", RunOptions::default())
            .await
            .is_err()
    );
}
