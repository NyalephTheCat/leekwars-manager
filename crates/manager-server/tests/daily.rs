//! The daily automation routes against the mock site of `manager-core`'s tests: an
//! account's day, the garden's opponents, garden fight plans (their JSON through the
//! protocol), routines (list, dry run, run, past runs). Nothing here talks to leekwars.com.

#[path = "../../manager-core/tests/common/mod.rs"]
mod common;

use std::sync::Arc;

use axum::Router;
use axum::body::Body;
use axum::http::{Method, Request, StatusCode, header};
use common::*;
use http_body_util::BodyExt;
use manager_protocol as proto;
use manager_server::{KEY_HEADER, ServeOptions, Server};
use serde_json::{Value, json};
use tower::ServiceExt;
use wiremock::matchers::{method, path};
use wiremock::{Mock, ResponseTemplate};

struct App {
    e: Env,
    router: Router,
    key: String,
    host: String,
    _server: Server,
}

impl App {
    async fn new(extra: &str) -> App {
        let e = env(extra).await;
        let manager = e.reopen(extra, false);
        App::over(e, manager).await
    }

    async fn over(e: Env, manager: manager_core::Manager) -> App {
        let manager = Arc::new(manager);
        let server = Server::bind(
            manager,
            ServeOptions {
                addr: "127.0.0.1:0".parse().unwrap(),
                web_dir: None,
            },
        )
        .await
        .unwrap();
        let host = format!("127.0.0.1:{}", server.local_addr().port());
        let token = server
            .launch_url()
            .split_once("#launch=")
            .unwrap()
            .1
            .to_owned();
        let mut app = App {
            e,
            router: server.router(),
            key: String::new(),
            host,
            _server: server,
        };
        let (status, body) = app
            .send(app.post(proto::routes::EXCHANGE, json!({ "token": token })))
            .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        app.key = body["key"].as_str().unwrap().to_owned();
        app
    }

    fn get(&self, uri: &str) -> Request<Body> {
        Request::builder()
            .uri(uri)
            .header(header::HOST, &self.host)
            .header("sec-fetch-site", "same-origin")
            .header(KEY_HEADER, &self.key)
            .body(Body::empty())
            .unwrap()
    }

    fn post(&self, uri: &str, body: Value) -> Request<Body> {
        Request::builder()
            .method(Method::POST)
            .uri(uri)
            .header(header::HOST, &self.host)
            .header(header::ORIGIN, format!("http://{}", self.host))
            .header("sec-fetch-site", "same-origin")
            .header(header::CONTENT_TYPE, "application/json")
            .header(KEY_HEADER, &self.key)
            .body(Body::from(body.to_string()))
            .unwrap()
    }

    async fn send(&self, request: Request<Body>) -> (StatusCode, Value) {
        let response = self.router.clone().oneshot(request).await.unwrap();
        let status = response.status();
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        let body = serde_json::from_slice(&bytes)
            .unwrap_or_else(|_| Value::String(String::from_utf8_lossy(&bytes).into_owned()));
        (status, body)
    }

    async fn ok<T: serde::de::DeserializeOwned>(&self, request: Request<Body>) -> T {
        let (status, body) = self.send(request).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        serde_json::from_value(body).unwrap()
    }
}

async fn mount_garden(a: &App) {
    get(
        &a.e.server,
        "garden/get",
        "key-alpha",
        json!({"garden": {"fights": 5, "max_fights": 100, "farmer_enabled": true,
            "team_enabled": false, "my_compositions": [], "team_fights": 0, "max_team_fights": 0,
            "battle_royale_fights": 10, "max_battle_royale_fights": 10,
            "battle_royale_enabled": true,
            "tournaments": {"farmer": false, "leeks": [], "compositions": []}}}),
    )
    .await;
    get(
        &a.e.server,
        &format!("garden/get-leek-opponents/{LEEK}"),
        "key-alpha",
        json!({"opponents": [{"id": 301, "name": "Foe", "level": 50, "talent": 80}]}),
    )
    .await;
    Mock::given(method("POST"))
        .and(path("/api/garden/start-solo-fight"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"fight": 77})))
        .mount(&a.e.server)
        .await;
}

#[tokio::test]
async fn daily_status_opponents_and_fight_plans() {
    let a = App::new("").await;
    mount_garden(&a).await;
    let day: proto::DailyStatus = a.ok(a.get(&proto::routes::daily("alpha"))).await;
    assert_eq!((day.fights, day.max_fights, day.br_fights), (5, 100, 10));
    assert_eq!(day.leeks[0].id, LEEK);
    let target = proto::FightTarget::Solo { leek: LEEK };
    let opponents: Vec<proto::Opponent> = a
        .ok(a.get(&proto::routes::opponents("alpha", &target)))
        .await;
    assert_eq!(opponents[0].id, 301);
    let (status, _) = a
        .send(a.get("/api/accounts/alpha/opponents?kind=solo"))
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    let request = proto::Request::GardenFight {
        account: "alpha".into(),
        target,
        count: 2,
        policy: proto::OpponentPolicy::Weakest,
        pacing: proto::Pacing::Fast,
        stop_on_level_up: false,
    };
    let s: proto::Submitted = a
        .ok(a.post(
            proto::routes::PLANS,
            serde_json::to_value(&request).unwrap(),
        ))
        .await;
    assert_eq!(s.plan.cost.fights, 2);
    assert!(matches!(
        s.plan.calls[0].params[1].value,
        proto::ParamValue::Opponent { .. }
    ));
    let outcome: proto::Outcome = a
        .ok(a.post(&proto::routes::confirm(&s.plan.id), Value::Null))
        .await;
    assert_eq!(outcome.state, proto::PlanState::Executed);
    assert_eq!(outcome.results[1].response["opponent"]["id"], 301);
    // Too many fights: refused.
    let request = json!({"action": "garden.fight", "account": "alpha",
        "target": {"kind": "solo", "leek": LEEK}, "count": 50});
    let (status, body) = a.send(a.post(proto::routes::PLANS, request)).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
}

const ROUTINE: &str = r#"
[[preapproved]]
name = "fights"
action = "garden.fight"
accounts = ["alpha"]
max_fights = 5

[[routine]]
name = "daily"
description = "fights"
steps = [{ action = "garden.fight", accounts = ["alpha"], fights = "all" }]
"#;

#[tokio::test]
async fn routines_list_preview_and_run() {
    let a = App::new(ROUTINE).await;
    mount_garden(&a).await;
    let list: Vec<proto::RoutineInfo> = a.ok(a.get(proto::routes::ROUTINES)).await;
    assert_eq!(list[0].name, "daily");
    assert!(list[0].runs.is_empty());
    let dry: proto::RoutineReport = a
        .ok(a.post(
            &proto::routes::routine_run("daily"),
            json!({"dry_run": true}),
        ))
        .await;
    assert!(dry.dry_run);
    assert_eq!(dry.steps[0].items[0].state, proto::ItemState::WouldRun);
    assert_eq!(dry.totals.fights, 5);
    let run: proto::RoutineReport = a
        .ok(a.post(&proto::routes::routine_run("daily"), json!({})))
        .await;
    assert_eq!(run.steps[0].items[0].state, proto::ItemState::Executed);
    assert_eq!(run.totals.executed, 1);
    let runs: Vec<proto::RoutineReport> = a
        .ok(a.get(&proto::routes::routine_runs(Some("daily"), 5)))
        .await;
    assert_eq!(runs.len(), 1);
    let list: Vec<proto::RoutineInfo> = a.ok(a.get(proto::routes::ROUTINES)).await;
    assert_eq!(list[0].runs.len(), 1);
    let (status, _) = a
        .send(a.post(&proto::routes::routine_run("nope"), json!({})))
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
}

/// A planner proposing the unspent capital on life, with its evidence.
#[derive(Debug)]
struct OnLife;

impl manager_core::LeekOptimizer for OnLife {
    fn name(&self) -> &str {
        "on-life"
    }
    fn reoptimize(
        &self,
        _ctx: &manager_core::ReoptContext,
        _game: &leekwars_data::GameData,
    ) -> Result<manager_core::Reoptimized, String> {
        Ok(manager_core::Reoptimized {
            change: Some(manager_core::ProposedChange::Capital {
                stat: "life".into(),
            }),
            evidence: manager_core::Evidence {
                planner: "on-life".into(),
                proposal: "spend:life".into(),
                tier: "spend".into(),
                validated: true,
                results: vec![manager_core::TypeEvidence {
                    kind: "solo".into(),
                    phase: "validation".into(),
                    elo: 30.0,
                    low: 5.0,
                    high: 55.0,
                    pairs: 100,
                    verdict: Some("stronger".into()),
                }],
                fights: 400,
                seconds: 2,
                ..manager_core::Evidence::default()
            },
            proposals: Vec::new(),
        })
    }
}

#[tokio::test]
async fn optimising_a_leek_gives_a_plan_with_its_evidence() {
    // Without a planner: refused, with the reason.
    let a = App::new("").await;
    let (status, body) = a
        .send(a.post(&proto::routes::optimize("alpha", LEEK), json!({})))
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert!(body["message"].as_str().unwrap().contains("no planner"));
    // With one: the plan (a dry run here), its evidence in the risks.
    let e = env("").await;
    let manager = manager_core::Manager::builder(manager_core::Paths::under(e.dir.path()))
        .config(config(&e.server, ""))
        .environment(false)
        .token("alpha", manager_core::Token::new("key-alpha"))
        .optimizer(Arc::new(OnLife))
        .build()
        .unwrap();
    let a = App::over(e, manager).await;
    let (status, body) = a
        .send(a.post(
            &proto::routes::optimize("alpha", LEEK),
            json!({"tier": "everything"}),
        ))
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    let o: proto::Optimization = a
        .ok(a.post(
            &proto::routes::optimize("alpha", LEEK),
            json!({"dry_run": true}),
        ))
        .await;
    let plan = o.submitted.unwrap().plan;
    assert_eq!(plan.action, "leek.capital");
    assert!(!plan.saved);
    assert!(matches!(
        plan.request,
        proto::Request::LeekCapital { evidence: Some(ref ev), .. } if ev.validated
    ));
    assert!(plan.risks.iter().any(|r| r.kind == "validated"));
    assert!(
        plan.risks
            .iter()
            .any(|r| r.message.starts_with("solo: +30 Elo"))
    );
}
