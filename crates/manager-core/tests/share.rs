//! Fight reproduction on the site against the mock site: the test scenario a fight becomes,
//! what is not expressible, the calls and credentials, the result and the comparison.
//! Nothing here talks to leekwars.com.

mod common;

use std::time::Duration;

use common::*;
use manager_core::secrets::SecretStore;
use manager_core::{
    Error, FightSource, IssueLevel, PlanState, ReproduceOptions, Request, Submitted,
};
use serde_json::{Value, json};
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

const SESSION: &str = "[accounts.alpha]\nsession = true\nlogin = \"Alpha\"";
const FIGHT: u64 = 5000;
const TEST_FIGHT: u64 = 9000;

async fn mount_fight(server: &MockServer, id: u64, body: Value) {
    Mock::given(method("GET"))
        .and(path(format!("/api/fight/get/{id}")))
        .respond_with(ResponseTemplate::new(200).set_body_json(body))
        .mount(server)
        .await;
}

/// Write endpoints of the test scenario, answering what the site answers.
async fn mount_writes(server: &MockServer) {
    for (endpoint, answer) in [
        ("test-leek/new", json!({"id": 31})),
        ("test-leek/update", json!({})),
        ("test-map/new", json!({"id": 64})),
        ("test-map/update", json!({})),
        ("test-scenario/new", json!({"id": 52})),
        ("test-scenario/update", json!({})),
        ("test-scenario/add-leek", json!({})),
        ("ai/test-scenario", json!({"fight": TEST_FIGHT})),
    ] {
        Mock::given(method("POST"))
            .and(path(format!("/api/{endpoint}")))
            .respond_with(ResponseTemplate::new(200).set_body_json(answer))
            .mount(server)
            .await;
    }
}

fn request(options: &ReproduceOptions) -> Request {
    Request::FightReproduce {
        account: "alpha".into(),
        source: FightSource::Fight(FIGHT),
        ai: options.ai.clone(),
        fallback_ai: options.fallback_ai.clone(),
        explicit_map: options.explicit_map,
    }
}

fn decode(body: &str) -> Vec<(String, String)> {
    body.split('&')
        .filter(|p| !p.is_empty())
        .map(|p| {
            let (k, v) = p.split_once('=').unwrap_or((p, ""));
            let un = |s: &str| {
                let s = s.replace('+', " ");
                let bytes = s.as_bytes();
                let mut out = Vec::new();
                let mut i = 0;
                while i < bytes.len() {
                    if bytes[i] == b'%' && i + 2 < bytes.len() {
                        let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).unwrap();
                        out.push(u8::from_str_radix(hex, 16).unwrap());
                        i += 3;
                    } else {
                        out.push(bytes[i]);
                        i += 1;
                    }
                }
                String::from_utf8(out).unwrap()
            };
            (un(k), un(v))
        })
        .collect()
}

fn param(body: &str, name: &str) -> String {
    decode(body)
        .into_iter()
        .find(|(k, _)| k == name)
        .map(|(_, v)| v)
        .unwrap_or_default()
}

#[tokio::test]
async fn a_fight_maps_onto_a_test_scenario() {
    let e = env("").await;
    mount_fight(&e.server, FIGHT, fight_record(FIGHT, 9, "Rival")).await;
    let options = ReproduceOptions {
        fallback_ai: Some("verdant/main.ls".into()),
        ..ReproduceOptions::default()
    };
    let r = e
        .manager
        .reproduction("alpha", &FightSource::Fight(FIGHT), &options)
        .await
        .unwrap();
    assert!(r.shareable, "{:?}", r.issues);
    assert_eq!(r.seed, Some(4242));
    assert_eq!(r.scenario_type, Some(1));
    assert_eq!(r.map.mode, "seed");
    // The summon is not a test leek; the leeks keep the fight-entity order.
    let names: Vec<_> = r.leeks.iter().map(|l| l.name.as_str()).collect();
    assert_eq!(names, ["Sprout", "Rival"]);
    let sprout = &r.leeks[0];
    assert_eq!(sprout.ai.as_deref(), Some("verdant/old.ls"));
    assert_eq!(sprout.owner.as_deref(), Some("alpha"));
    assert_eq!(sprout.data["life"], 800);
    assert_eq!(sprout.data["frequency"], 110);
    assert_eq!(sprout.data["chips"], json!([1, 2]));
    assert_eq!(r.leeks[1].ai.as_deref(), Some("verdant/main.ls"));
    assert_eq!(r.leeks[1].scenario_team, 1);
    let subjects: Vec<_> = r.issues.iter().map(|i| i.subject.as_str()).collect();
    for s in [
        "context",
        "components",
        "identity",
        "map",
        "Sprout",
        "Rival",
    ] {
        assert!(subjects.contains(&s), "{s} in {subjects:?}");
    }
    // 2 × (new + update) + scenario new + update + 2 add-leek + run.
    let endpoints: Vec<_> = r.calls.iter().map(|c| c.endpoint.as_str()).collect();
    assert_eq!(
        endpoints,
        [
            "test-leek/new",
            "test-leek/update",
            "test-leek/new",
            "test-leek/update",
            "test-scenario/new",
            "test-scenario/update",
            "test-scenario/add-leek",
            "test-scenario/add-leek",
            "ai/test-scenario"
        ]
    );
    // No session: the test endpoints need one; the run itself takes the key.
    assert_eq!(
        r.missing_credentials.len(),
        1,
        "{:?}",
        r.missing_credentials
    );
    assert!(r.missing_credentials[0].contains("session"));
    let err = e.manager.plan(request(&options)).await.unwrap_err();
    assert!(matches!(err, Error::NeedsScope { .. }), "{err}");
}

#[tokio::test]
async fn unknown_ais_and_bosses_are_not_shareable() {
    let e = env(SESSION).await;
    e.secrets.set("alpha", "sess-alpha").unwrap();
    mount_fight(&e.server, FIGHT, fight_record(FIGHT, 9, "Rival")).await;
    let r = e
        .manager
        .reproduction(
            "alpha",
            &FightSource::Fight(FIGHT),
            &ReproduceOptions::default(),
        )
        .await
        .unwrap();
    assert!(!r.shareable);
    assert!(r.calls.is_empty());
    assert!(
        r.issues
            .iter()
            .any(|i| i.level == IssueLevel::Blocking && i.subject == "Rival")
    );
    let err = e
        .manager
        .plan(request(&ReproduceOptions::default()))
        .await
        .unwrap_err();
    assert!(
        matches!(&err, Error::Refused(m) if m.contains("not shareable")),
        "{err}"
    );

    // A boss fight, an AI that is not on the account, a frequency below a test leek's.
    let mut boss = fight_record(FIGHT + 1, 9, "Rival");
    boss["type"] = json!(4);
    boss["data"]["leeks"][1]["frequency"] = json!(50);
    let r = e
        .manager
        .reproduction(
            "alpha",
            &FightSource::Record(boss.to_string()),
            &ReproduceOptions {
                ai: Some("nowhere.ls".into()),
                ..ReproduceOptions::default()
            },
        )
        .await
        .unwrap();
    let blocking: Vec<_> = r
        .issues
        .iter()
        .filter(|i| i.level == IssueLevel::Blocking)
        .map(|i| i.message.clone())
        .collect();
    assert!(blocking.iter().any(|m| m.contains("boss")), "{blocking:?}");
    assert!(blocking.iter().any(|m| m.contains("nowhere.ls")));
    assert!(blocking.iter().any(|m| m.contains("frequency 50")));
}

#[tokio::test]
async fn the_reproduction_runs_and_compares_with_its_source() {
    let e = env(SESSION).await;
    e.secrets.set("alpha", "sess-alpha").unwrap();
    // The rival belongs to account beta (farmer 8): its current AI there is used.
    mount_fight(&e.server, FIGHT, fight_record(FIGHT, 8, "Sprout")).await;
    let mut test_fight = fight_record(TEST_FIGHT, 8, "Sprout");
    test_fight["context"] = json!(0);
    mount_fight(&e.server, TEST_FIGHT, test_fight).await;
    mount_writes(&e.server).await;
    let Submitted { plan, outcome } = e
        .manager
        .submit(request(&ReproduceOptions::default()))
        .await
        .unwrap();
    assert!(outcome.is_none(), "never confirmed without the owner");
    assert_eq!(plan.action, "fight.reproduce");
    assert!(
        plan.title.contains(&format!("fight {FIGHT}")),
        "{}",
        plan.title
    );
    assert_eq!(plan.calls.len(), 9);
    assert!(
        plan.warnings
            .iter()
            .any(|w| w.contains("current AI `verdant/old.ls`"))
    );
    let outcome = e.manager.confirm(&plan.id).await.unwrap();
    assert_eq!(outcome.state, PlanState::Executed, "{outcome:?}");

    let leeks = received(&e.server, "test-leek/update").await;
    assert_eq!(leeks.len(), 2);
    assert_eq!(leeks[0].0, "Bearer sess-alpha");
    assert_eq!(param(&leeks[0].1, "id"), "31");
    let data: Value = serde_json::from_str(&param(&leeks[0].1, "data")).unwrap();
    assert_eq!(data["name"], "Sprout");
    assert_eq!(data["weapons"], json!([37]));
    let scenario = received(&e.server, "test-scenario/update").await;
    assert_eq!(param(&scenario[0].1, "id"), "52");
    let data: Value = serde_json::from_str(&param(&scenario[0].1, "data")).unwrap();
    assert_eq!(data, json!({"type": 1, "seed": 4242}));
    let added = received(&e.server, "test-scenario/add-leek").await;
    let added: Vec<(String, String, String)> = added
        .iter()
        .map(|(_, b)| (param(b, "scenario_id"), param(b, "team"), param(b, "ai")))
        .collect();
    assert_eq!(
        added,
        [
            ("52".into(), "0".into(), "verdant/old.ls".into()),
            ("52".into(), "1".into(), "verdant/old.ls".into())
        ]
    );
    let run = received(&e.server, "ai/test-scenario").await;
    assert_eq!(run[0].0, "Bearer key-alpha", "the run takes the API key");
    assert_eq!(param(&run[0].1, "scenario_id"), "52");

    let result = e
        .manager
        .reproduction_result(&plan.id, Duration::ZERO)
        .await
        .unwrap();
    assert_eq!(result.fight_id, TEST_FIGHT);
    assert_eq!(result.source_id, FIGHT);
    assert_eq!(
        result.url,
        format!("https://leekwars.com/fight/{TEST_FIGHT}")
    );
    let c = result.comparison.unwrap();
    assert!(c.identical && c.same_winner && c.same_map, "{c:?}");

    // The comparison on its own, record against id.
    let mut other = fight_record(FIGHT, 8, "Sprout");
    other["data"]["actions"][5] = json!([7, 0]);
    other["winner"] = json!(2);
    let c = e
        .manager
        .compare_fights(
            &FightSource::Record(other.to_string()),
            &FightSource::Fight(FIGHT),
        )
        .await
        .unwrap();
    assert!(!c.identical && !c.same_winner);
    let d = c.divergence.unwrap();
    assert_eq!((d.index, d.turn), (5, 2));

    // Plans of another kind have no reproduction.
    let err = e
        .manager
        .reproduction_result("nope", Duration::ZERO)
        .await
        .unwrap_err();
    assert!(matches!(err, Error::UnknownPlan(_)));
}

#[tokio::test]
async fn an_explicit_map_goes_through_a_test_map() {
    let e = env(SESSION).await;
    e.secrets.set("alpha", "sess-alpha").unwrap();
    mount_fight(&e.server, FIGHT, fight_record(FIGHT, 9, "Rival")).await;
    mount_writes(&e.server).await;
    let options = ReproduceOptions {
        ai: Some("verdant/main.ls".into()),
        explicit_map: true,
        ..ReproduceOptions::default()
    };
    let plan = e.manager.plan(request(&options)).await.unwrap();
    let endpoints: Vec<_> = plan.calls.iter().map(|c| c.endpoint.as_str()).collect();
    assert_eq!(
        &endpoints[4..8],
        [
            "test-map/new",
            "test-map/update",
            "test-scenario/new",
            "test-scenario/update"
        ]
    );
    let shown = plan.calls[7].to_string();
    assert!(shown.contains("<call 5 /id>"), "{shown}");
    let outcome = e.manager.confirm(&plan.id).await.unwrap();
    assert_eq!(outcome.state, PlanState::Executed, "{outcome:?}");
    let map = received(&e.server, "test-map/update").await;
    let data: Value = serde_json::from_str(&param(&map[0].1, "data")).unwrap();
    assert_eq!(
        data,
        json!({"obstacles": {"35": 1, "122": 2, "200": 1}, "team1": [100], "team2": [500]})
    );
    let scenario = received(&e.server, "test-scenario/update").await;
    let data: Value = serde_json::from_str(&param(&scenario[0].1, "data")).unwrap();
    assert_eq!(data, json!({"type": 1, "seed": 4242, "map": 64}));
    let added = received(&e.server, "test-scenario/add-leek").await;
    assert!(
        added
            .iter()
            .all(|(_, b)| param(b, "ai") == "verdant/main.ls")
    );
}

#[tokio::test]
async fn read_only_reproductions_are_dry_runs() {
    let e = env_with(SESSION, true).await;
    e.secrets.set("alpha", "sess-alpha").unwrap();
    mount_fight(&e.server, FIGHT, fight_record(FIGHT, 9, "Rival")).await;
    let plan = e
        .manager
        .plan(request(&ReproduceOptions {
            fallback_ai: Some("verdant/main.ls".into()),
            ..ReproduceOptions::default()
        }))
        .await
        .unwrap();
    assert!(!plan.saved);
    assert!(plan.id.starts_with("dry-"));
    assert!(e.manager.confirm(&plan.id).await.is_err());
    assert!(
        e.server
            .received_requests()
            .await
            .unwrap()
            .iter()
            .all(|r| r.method.as_str() == "GET"),
        "a dry run only reads"
    );
}
