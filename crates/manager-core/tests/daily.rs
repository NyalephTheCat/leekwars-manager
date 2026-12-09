//! Daily automation against the mock site: garden fights (opponent chosen at execution, the
//! busy retry, the fight limits of pre-approvals), tournament and battle royale
//! registrations, routines (dry runs, unattended runs, idempotence per day) and the
//! incremental harvest. Nothing here talks to leekwars.com.

mod common;

use std::sync::Arc;
use std::time::Duration;

use common::*;
use manager_core::routine::{ItemState, RunOptions};
use manager_core::secrets::SecretStore;
use manager_core::{
    Entrant, Error, FightTarget, Manager, Opponent, OpponentPolicy, OpponentPredictor, Paths,
    PlanState, Request, Token,
};
use serde_json::{Value, json};
use wiremock::matchers::{method, path};
use wiremock::{Mock, ResponseTemplate};

const COMPOSITION: u64 = 31;

fn garden_json(fights: i64) -> Value {
    json!({"garden": {
        "fights": fights, "max_fights": 100, "farmer_enabled": false, "team_enabled": true,
        "my_compositions": [{"id": COMPOSITION, "name": "Squad", "team_name": "Team",
                             "fights": 3, "talent": 900, "level": 10}],
        "team_fights": 3, "max_team_fights": 10,
        "battle_royale_fights": 10, "max_battle_royale_fights": 10,
        "battle_royale_enabled": true,
        "tournaments": {"farmer": true, "leeks": [], "compositions": [COMPOSITION]}
    }})
}

/// Garden state, opponents and fight starts for account alpha.
async fn garden(e: &Env, fights: i64) {
    get(&e.server, "garden/get", "key-alpha", garden_json(fights)).await;
    get(
        &e.server,
        &format!("garden/get-leek-opponents/{LEEK}"),
        "key-alpha",
        json!({"opponents": [
            {"id": 201, "name": "Big", "level": 50, "talent": 500, "fights": 0},
            {"id": 202, "name": "Small", "level": 52, "talent": 100, "fights": 0},
            {"id": 203, "name": "Smaller", "level": 49, "talent": 100, "fights": 0}
        ]}),
    )
    .await;
}

async fn starts(e: &Env, endpoint: &str, times: u64) {
    Mock::given(method("POST"))
        .and(path(format!("/api/{endpoint}")))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"fight": 9001})))
        .expect(times)
        .mount(&e.server)
        .await;
}

/// `leek/get-private/11` with registration states (over the default mock).
async fn registrations(e: &Env, tournament: bool, auto_br: bool) {
    let mut leek = leek_json(&[], json!([]), json!([]), json!([]));
    leek["tournament"] = json!({"registered": tournament, "current": null});
    leek["auto_br"] = json!(auto_br);
    Mock::given(method("GET"))
        .and(path(format!("/api/leek/get-private/{LEEK}")))
        .respond_with(ResponseTemplate::new(200).set_body_json(leek))
        .with_priority(1)
        .mount(&e.server)
        .await;
}

fn solo(count: u32, policy: OpponentPolicy) -> Request {
    Request::GardenFight {
        account: "alpha".into(),
        target: FightTarget::Solo { leek: LEEK },
        count,
        policy,
    }
}

/// A manager over the env's directory and mocks with other options.
fn manager(e: &Env, extra: &str, predictor: Option<Arc<dyn OpponentPredictor>>) -> Manager {
    let mut b = Manager::builder(Paths::under(e.dir.path()))
        .config(config(&e.server, extra))
        .environment(false)
        .token("alpha", Token::new("key-alpha"))
        .token("beta", Token::new("key-beta"))
        .secrets(Arc::clone(&e.secrets) as Arc<dyn SecretStore>)
        .clock(Arc::clone(&e.clock) as Arc<dyn manager_core::clock::Clock>)
        .busy_retry(Duration::from_millis(5));
    if let Some(p) = predictor {
        b = b.predictor(p);
    }
    b.build().unwrap()
}

#[tokio::test]
async fn garden_fights_choose_their_opponent_at_execution() {
    let e = env("").await;
    garden(&e, 10).await;
    starts(&e, "garden/start-solo-fight", 2).await;
    let plan = e
        .manager
        .plan(solo(2, OpponentPolicy::Weakest))
        .await
        .unwrap();
    assert_eq!(plan.calls.len(), 2);
    assert_eq!(plan.cost.fights, 2);
    assert_eq!(plan.title, "Start 2 solo garden fights");
    assert_eq!(plan.changes[0].before, "10");
    assert_eq!(plan.changes[0].after, "8");
    assert!(plan.risks.iter().any(|r| r.kind == "fights"));
    assert!(
        plan.calls[0]
            .to_string()
            .contains("target_id=<opponent: weakest>")
    );
    let outcome = e.manager.confirm(&plan.id).await.unwrap();
    assert_eq!(outcome.state, PlanState::Executed);
    assert_eq!(outcome.results[0].response["fight"], 9001);
    assert_eq!(outcome.results[0].response["opponent"]["id"], 203);
    let sent = received(&e.server, "garden/start-solo-fight").await;
    assert_eq!(sent.len(), 2);
    assert_eq!(sent[0].0, "Bearer key-alpha");
    assert_eq!(sent[0].1, format!("leek_id={LEEK}&target_id=203"));
    // The opponents were read once per fight, at execution.
    let reads = received(&e.server, &format!("garden/get-leek-opponents/{LEEK}")).await;
    assert_eq!(reads.len(), 2);
}

#[tokio::test]
async fn garden_fight_refusals() {
    let e = env("").await;
    garden(&e, 3).await;
    let refused = |r: Result<manager_core::Plan, Error>| {
        assert!(matches!(r, Err(Error::Refused(_))), "{r:?}");
    };
    refused(e.manager.plan(solo(4, OpponentPolicy::Weakest)).await);
    refused(e.manager.plan(solo(0, OpponentPolicy::Weakest)).await);
    // Batches are for LW+ farmers; the predictor needs to be installed.
    refused(e.manager.plan(solo(5, OpponentPolicy::Batch)).await);
    refused(e.manager.plan(solo(1, OpponentPolicy::Predictor)).await);
    refused(
        e.manager
            .plan(Request::GardenFight {
                account: "alpha".into(),
                target: FightTarget::Farmer,
                count: 1,
                policy: OpponentPolicy::Weakest,
            })
            .await,
    );
    refused(
        e.manager
            .plan(Request::GardenFight {
                account: "alpha".into(),
                target: FightTarget::Team { composition: 99 },
                count: 1,
                policy: OpponentPolicy::Weakest,
            })
            .await,
    );
    let err = e
        .manager
        .plan(Request::GardenFight {
            account: "alpha".into(),
            target: FightTarget::Solo { leek: 999 },
            count: 1,
            policy: OpponentPolicy::Weakest,
        })
        .await
        .unwrap_err();
    assert!(matches!(err, Error::UnknownLeek { .. }));
    // A team fight within the composition's fights is fine.
    let plan = e
        .manager
        .plan(Request::GardenFight {
            account: "alpha".into(),
            target: FightTarget::Team {
                composition: COMPOSITION,
            },
            count: 3,
            policy: OpponentPolicy::Suggested,
        })
        .await
        .unwrap();
    assert_eq!(plan.calls[0].endpoint, "garden/start-team-fight");
}

#[derive(Debug)]
struct FavoursBig;

impl OpponentPredictor for FavoursBig {
    fn name(&self) -> &str {
        "test"
    }
    fn win_probability(&self, _: &str, _: &FightTarget, o: &Opponent) -> Option<f64> {
        Some(if o.id == 201 { 0.8 } else { 0.3 })
    }
}

#[tokio::test]
async fn predictor_policy_and_busy_retry() {
    let e = env("").await;
    garden(&e, 10).await;
    // The site refuses once while the previous fight is generated, then accepts.
    Mock::given(method("POST"))
        .and(path("/api/garden/start-solo-fight"))
        .respond_with(
            ResponseTemplate::new(400)
                .set_body_json(json!({"error": "error_fight_already_has_fight_in_generation"})),
        )
        .up_to_n_times(1)
        .with_priority(1)
        .mount(&e.server)
        .await;
    starts(&e, "garden/start-solo-fight", 1).await;
    let m = manager(&e, "", Some(Arc::new(FavoursBig)));
    let plan = m.plan(solo(1, OpponentPolicy::Predictor)).await.unwrap();
    assert!(plan.warnings[0].contains("test"));
    let outcome = m.confirm(&plan.id).await.unwrap();
    assert_eq!(outcome.state, PlanState::Executed, "{outcome:?}");
    let sent = received(&e.server, "garden/start-solo-fight").await;
    assert_eq!(sent.len(), 2);
    assert!(sent[1].1.ends_with("target_id=201"));
}

#[tokio::test]
async fn batches_for_lwplus_farmers() {
    let e = env("").await;
    garden(&e, 40).await;
    let mut farmer = farmer_json(7, 10);
    farmer["farmer"]["lwplus"] = json!(true);
    Mock::given(method("GET"))
        .and(path("/api/farmer/get-from-token"))
        .respond_with(ResponseTemplate::new(200).set_body_json(farmer))
        .with_priority(1)
        .mount(&e.server)
        .await;
    starts(&e, "garden/start-solo-fight-batch", 2).await;
    let plan = e
        .manager
        .plan(solo(30, OpponentPolicy::Batch))
        .await
        .unwrap();
    let counts: Vec<String> = plan
        .calls
        .iter()
        .map(|c| c.params.last().unwrap().value.clone())
        .map(|v| match v {
            manager_core::plan::ParamValue::Text(t) => t,
            other => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(counts, ["20", "10"]);
    let outcome = e.manager.confirm(&plan.id).await.unwrap();
    assert_eq!(outcome.state, PlanState::Executed);
    let err = e
        .manager
        .plan(solo(7, OpponentPolicy::Batch))
        .await
        .unwrap_err();
    assert!(matches!(err, Error::Refused(_)));
}

const FIGHTS_OK: &str = r#"
[[preapproved]]
name = "daily fights"
action = "garden.fight"
accounts = ["alpha"]
max_fights = 3
"#;

#[tokio::test]
async fn preapproved_fights_within_the_daily_limit() {
    let e = env(FIGHTS_OK).await;
    garden(&e, 10).await;
    starts(&e, "garden/start-solo-fight", 3).await;
    let first = e
        .manager
        .submit(solo(2, OpponentPolicy::Weakest))
        .await
        .unwrap();
    assert_eq!(first.plan.preapproval.as_deref(), Some("daily fights"));
    assert_eq!(first.outcome.unwrap().state, PlanState::Executed);
    // 2 started + 2 more > 3: this one waits for the user.
    let second = e
        .manager
        .submit(solo(2, OpponentPolicy::Weakest))
        .await
        .unwrap();
    assert!(second.outcome.is_none());
    assert_eq!(second.plan.preapproval, None);
    let third = e
        .manager
        .submit(solo(1, OpponentPolicy::Weakest))
        .await
        .unwrap();
    assert_eq!(third.plan.preapproval.as_deref(), Some("daily fights"));
    third.outcome.unwrap();
    // A day later the count starts again; without `max_fights` nothing is covered.
    e.clock.advance(24 * 3600 + 1);
    let later = e
        .manager
        .preview(solo(3, OpponentPolicy::Weakest))
        .await
        .unwrap();
    assert_eq!(later.preapproval.as_deref(), Some("daily fights"));
    assert!(!later.saved);
    let m = manager(
        &e,
        "[[preapproved]]\nname = \"x\"\naction = \"garden.fight\"\naccounts = [\"*\"]",
        None,
    );
    assert_eq!(
        m.preview(solo(1, OpponentPolicy::Weakest))
            .await
            .unwrap()
            .preapproval,
        None
    );
}

#[tokio::test]
async fn tournament_registrations() {
    let e = env("").await;
    garden(&e, 10).await;
    registrations(&e, false, false).await;
    expect_post(&e.server, "leek/register-tournament", 1).await;
    expect_post(&e.server, "team/register-tournament", 0).await;
    let plan = e
        .manager
        .plan(Request::TournamentRegister {
            account: "alpha".into(),
            entrants: vec![
                Entrant::Leek { leek: LEEK },
                Entrant::Team {
                    composition: COMPOSITION,
                },
            ],
        })
        .await
        .unwrap();
    // The composition is registered already: one call.
    assert_eq!(plan.calls.len(), 1);
    assert_eq!(plan.title, "Register 1 entry to tournaments");
    assert_eq!(plan.changes[0].after, "registered");
    e.manager.confirm(&plan.id).await.unwrap();
    assert_eq!(
        received(&e.server, "leek/register-tournament").await[0].1,
        format!("leek_id={LEEK}")
    );
    // The farmer tournament needs two leeks.
    let err = e
        .manager
        .plan(Request::TournamentRegister {
            account: "alpha".into(),
            entrants: vec![Entrant::Farmer],
        })
        .await
        .unwrap_err();
    assert!(matches!(err, Error::Refused(_)));
    // Unregistering the composition.
    let plan = e
        .manager
        .plan(Request::TournamentUnregister {
            account: "alpha".into(),
            entrants: vec![Entrant::Team {
                composition: COMPOSITION,
            }],
        })
        .await
        .unwrap();
    assert_eq!(plan.calls[0].endpoint, "team/unregister-tournament");
    assert_eq!(
        plan.calls[0].to_string(),
        "Post team/unregister-tournament composition_id=31 [alpha · key]"
    );
}

#[tokio::test]
async fn battle_royale_needs_a_session() {
    let e = env("[accounts.alpha]\nsession = true").await;
    garden(&e, 10).await;
    registrations(&e, true, false).await;
    let request = Request::BrRegister {
        account: "alpha".into(),
        leeks: vec![LEEK],
    };
    let err = e.manager.plan(request.clone()).await.unwrap_err();
    assert!(matches!(err, Error::NeedsScope { .. }), "{err}");
    e.secrets.set("alpha", "sess-alpha").unwrap();
    expect_post(&e.server, "leek/register-auto-br", 1).await;
    let plan = e.manager.plan(request).await.unwrap();
    assert_eq!(plan.calls[0].via, manager_core::scope::Credential::Session);
    assert!(plan.risks.iter().any(|r| r.kind == "session"));
    e.manager.confirm(&plan.id).await.unwrap();
    assert_eq!(
        received(&e.server, "leek/register-auto-br").await[0].0,
        "Bearer sess-alpha"
    );
    // Nothing to do (and no session needed) when it is already as wanted.
    let e2 = env("").await;
    registrations(&e2, true, true).await;
    let plan = e2
        .manager
        .plan(Request::BrRegister {
            account: "alpha".into(),
            leeks: vec![LEEK],
        })
        .await
        .unwrap();
    assert!(plan.calls.is_empty());
}

const ROUTINE: &str = r#"
[[preapproved]]
name = "fights"
action = "garden.fight"
accounts = ["alpha"]
max_fights = 10

[[preapproved]]
name = "tournaments"
action = "tournament.register"
accounts = ["*"]

[[routine]]
name = "daily"
steps = [
    { action = "garden.fight", accounts = ["alpha"], fights = 2, policy = "weakest" },
    { action = "tournament.register", accounts = ["alpha"], entrants = ["leeks"] },
    { action = "tournament.unregister", accounts = ["alpha"], entrants = ["teams"] },
]
"#;

#[tokio::test]
async fn routines_run_through_plans_once_a_day() {
    let e = env(ROUTINE).await;
    garden(&e, 10).await;
    registrations(&e, false, false).await;
    starts(&e, "garden/start-solo-fight", 4).await;
    expect_post(&e.server, "leek/register-tournament", 2).await;
    expect_post(&e.server, "team/unregister-tournament", 0).await;

    let routines = e.manager.routines().unwrap();
    assert_eq!(routines.len(), 1);
    assert!(
        routines[0].problems.is_empty(),
        "{:?}",
        routines[0].problems
    );
    assert!(routines[0].steps[0].summary.contains("2 fights per leek"));

    // Dry run: what would run, what needs the user; nothing stored or sent.
    let dry = e
        .manager
        .run_routine(
            "daily",
            RunOptions {
                dry_run: true,
                ..RunOptions::default()
            },
        )
        .await
        .unwrap();
    let states: Vec<ItemState> = dry
        .steps
        .iter()
        .flat_map(|s| &s.items)
        .map(|i| i.state)
        .collect();
    assert_eq!(
        states,
        [
            ItemState::WouldRun,
            ItemState::WouldRun,
            ItemState::NeedsApproval
        ]
    );
    assert_eq!(dry.totals.fights, 2);
    assert!(e.manager.plans(true).unwrap().is_empty());
    assert!(e.manager.routine_runs(None, 5).unwrap().is_empty());

    // Unattended: the pre-approved steps run, the other is not even planned.
    let run = e
        .manager
        .run_routine(
            "daily",
            RunOptions {
                unattended: true,
                ..RunOptions::default()
            },
        )
        .await
        .unwrap();
    assert!(run.ok());
    let states: Vec<ItemState> = run
        .steps
        .iter()
        .flat_map(|s| &s.items)
        .map(|i| i.state)
        .collect();
    assert_eq!(
        states,
        [
            ItemState::Executed,
            ItemState::Executed,
            ItemState::NeedsApproval
        ]
    );
    assert_eq!(run.totals.fights, 2);
    assert!(e.manager.plans(false).unwrap().is_empty());

    // Again the same day, by hand: what ran is done, the rest is planned for the user.
    let again = e
        .manager
        .run_routine("daily", RunOptions::default())
        .await
        .unwrap();
    let states: Vec<ItemState> = again
        .steps
        .iter()
        .flat_map(|s| &s.items)
        .map(|i| i.state)
        .collect();
    assert_eq!(
        states,
        [ItemState::Done, ItemState::Done, ItemState::Pending]
    );
    let pending = again.steps[2].items[0].plan_id.clone().unwrap();
    assert_eq!(e.manager.plans(false).unwrap()[0].id, pending);
    // A third run reuses the pending plan rather than planning again.
    let third = e
        .manager
        .run_routine("daily", RunOptions::default())
        .await
        .unwrap();
    assert_eq!(
        third.steps[2].items[0].plan_id.as_deref(),
        Some(pending.as_str())
    );
    assert_eq!(e.manager.plans(false).unwrap().len(), 1);

    // The next day everything runs again.
    e.clock.advance(24 * 3600);
    let next = e
        .manager
        .run_routine(
            "daily",
            RunOptions {
                unattended: true,
                ..RunOptions::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(next.steps[0].items[0].state, ItemState::Executed);
    assert_eq!(next.steps[1].items[0].state, ItemState::Executed);
    assert_ne!(next.day, run.day);

    let runs = e.manager.routine_runs(Some("daily"), 10).unwrap();
    assert_eq!(runs.len(), 4);
    assert_eq!(runs[0].day, next.day);
    assert_eq!(e.manager.routines().unwrap()[0].runs.len(), 4);
    // Read-only managers only ever dry-run.
    let ro = e.reopen(ROUTINE, true);
    let dry = ro
        .run_routine("daily", RunOptions::default())
        .await
        .unwrap();
    assert!(dry.dry_run);
}

#[tokio::test]
async fn routine_refusals() {
    let e = env(r#"
[[routine]]
name = "bad"
steps = [{ action = "market.buy" }]
[[routine]]
name = "fights"
steps = [{ action = "garden.fight", accounts = ["alpha"], fights = "all", keep = 8 }]
"#)
    .await;
    garden(&e, 10).await;
    let err = e
        .manager
        .run_routine("bad", RunOptions::default())
        .await
        .unwrap_err();
    assert!(matches!(err, Error::Config(_)), "{err}");
    assert!(
        e.manager
            .run_routine("none", RunOptions::default())
            .await
            .is_err()
    );
    // 10 fights, 8 kept: 2 to start; not pre-approved, so a plan waits.
    let r = e
        .manager
        .run_routine("fights", RunOptions::default())
        .await
        .unwrap();
    let item = &r.steps[0].items[0];
    assert_eq!(item.state, ItemState::Pending);
    let plan = e
        .manager
        .plan_by_id(item.plan_id.as_ref().unwrap())
        .unwrap();
    assert_eq!(plan.cost.fights, 2);
}

#[tokio::test]
async fn harvest_is_incremental() {
    let e = env("").await;
    // The histories list 100 and 102 once, then nothing (they left the window).
    for (endpoint, body) in [
        (
            "history/get-farmer-history/7",
            json!({"fights": [{"id": 100, "status": 2}]}),
        ),
        (
            &format!("history/get-leek-history/{LEEK}") as &str,
            json!({"fights": [{"id": 102, "status": 2}]}),
        ),
    ] {
        Mock::given(path(format!("/api/{endpoint}")))
            .respond_with(ResponseTemplate::new(200).set_body_json(body))
            .up_to_n_times(1)
            .with_priority(1)
            .mount(&e.server)
            .await;
        Mock::given(path(format!("/api/{endpoint}")))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"fights": []})))
            .mount(&e.server)
            .await;
    }
    for id in [100, 102] {
        Mock::given(path(format!("/api/fight/get/{id}")))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "id": id, "date": 1_796_818_623, "status": 2, "data": {}
            })))
            .expect(1)
            .mount(&e.server)
            .await;
    }
    let dir = e.dir.path().join("fights");
    let first = e
        .manager
        .harvest_fights(&["alpha".into()], Some(&dir), 1)
        .await
        .unwrap();
    assert_eq!((first.missing, first.added, first.left), (2, 1, 1));
    assert_eq!(first.accounts[0].last_run, None);
    // The second run finds nothing new in the histories but fetches what was queued.
    let second = e
        .manager
        .harvest_fights(&["alpha".into()], Some(&dir), 10)
        .await
        .unwrap();
    assert_eq!(
        (second.missing, second.queued, second.added, second.left),
        (1, 1, 1, 0)
    );
    assert!(second.accounts[0].last_run.is_some());
    let corpus = leekwars_fightlog::corpus::Corpus::new(&dir);
    assert_eq!(corpus.raw_records().unwrap().count(), 2);
    assert_eq!(
        corpus.set("mine").unwrap().into_iter().collect::<Vec<_>>(),
        [100, 102]
    );
    let third = e
        .manager
        .harvest_fights(&["alpha".into()], Some(&dir), 10)
        .await
        .unwrap();
    assert_eq!((third.missing, third.added), (0, 0));
}
