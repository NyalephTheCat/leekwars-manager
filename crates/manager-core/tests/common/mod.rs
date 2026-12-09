//! A manager wired to a local mock of the site: account `alpha` (API key `key-alpha`,
//! farmer 7, leek 11 "Sprout" level 50) and account `beta` (key `key-beta`, farmer 8).
#![allow(dead_code)]

use std::sync::Arc;

use leekwars_data::Stat;
use leekwars_data::rules::{base_stats, total_capital};
use manager_core::clock::ManualClock;
use manager_core::secrets::{MemoryStore, SecretStore};
use manager_core::{Config, Manager, Paths, Token};
use serde_json::{Value, json};
use tempfile::TempDir;
use wiremock::matchers::{header, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

pub const LEEK: u64 = 11;
pub const LEVEL: u16 = 50;
pub const T0: i64 = 1_800_000_000;

pub struct Env {
    pub server: MockServer,
    pub dir: TempDir,
    pub clock: Arc<ManualClock>,
    pub secrets: Arc<MemoryStore>,
    pub manager: Manager,
}

impl Env {
    /// Another manager over the same directory and mocks (e.g. read-only).
    pub fn reopen(&self, extra: &str, read_only: bool) -> Manager {
        build(
            &self.server,
            &self.dir,
            &self.clock,
            &self.secrets,
            extra,
            read_only,
        )
    }
}

pub fn config(server: &MockServer, extra: &str) -> Config {
    Config::parse(&format!(
        r#"
        {extra}
        [api]
        base_url = "{}/api/"
        min_interval_ms = 0
        key_scope = "account"
        "#,
        server.uri()
    ))
    .unwrap()
}

fn build(
    server: &MockServer,
    dir: &TempDir,
    clock: &Arc<ManualClock>,
    secrets: &Arc<MemoryStore>,
    extra: &str,
    read_only: bool,
) -> Manager {
    Manager::builder(Paths::under(dir.path()))
        .config(config(server, extra))
        .environment(false)
        .token("alpha", Token::new("key-alpha"))
        .token("beta", Token::new("key-beta"))
        .secrets(Arc::clone(secrets) as Arc<dyn SecretStore>)
        .clock(Arc::clone(clock) as Arc<dyn manager_core::clock::Clock>)
        .read_only(read_only)
        .busy_retry(std::time::Duration::from_millis(5))
        .fight_poll(std::time::Duration::from_millis(1))
        .build()
        .unwrap()
}

/// Characteristics of a level-50 leek with `extra` points bought.
pub fn leek_json(extra: &[(Stat, i32)], weapons: Value, chips: Value, components: Value) -> Value {
    let mut stats = base_stats(LEVEL).unwrap();
    for &(s, v) in extra {
        stats[s] += v;
    }
    let mut leek = json!({
        "id": LEEK, "name": "Sprout", "level": LEVEL, "talent": 100,
        "capital": total_capital(LEVEL).unwrap(),
        "weapons": weapons, "chips": chips, "components": components,
        "ai": {"path": "verdant/old.ls"}, "fights": [],
    });
    for s in Stat::ALL {
        leek[s.api_name()] = json!(stats[s]);
        leek[format!("total_{}", s.api_name())] = json!(stats[s]);
    }
    leek
}

pub fn farmer_json(id: u64, habs: u64) -> Value {
    json!({"farmer": {
        "id": id, "name": format!("Farmer{id}"), "habs": habs, "crystals": 20,
        "leeks": {"11": {"id": LEEK, "name": "Sprout", "level": LEVEL, "capital": 0, "talent": 100,
                         "ai_path": "verdant/old.ls"}},
        "weapons": [{"id": 500, "template": 37, "quantity": 1}],
        "chips": [{"id": 501, "template": 1, "quantity": 1}],
        "potions": [{"id": 900, "template": 49, "quantity": 2}, {"id": 901, "template": 58, "quantity": 1}],
        "alterations": [{"id": 950, "template": 530, "quantity": 5}],
        "components": [{"id": 700, "template": 290, "quantity": 1, "stats": null}],
        "resources": [], "schemes": [], "hats": [], "pomps": [],
        "fight_history": []
    }})
}

pub fn tree_json(current_ai: &str) -> Value {
    json!({
        "files": [
            {"path": "verdant/main.ls", "mtime": 1, "valid": true, "version": 4},
            {"path": "verdant/old.ls", "mtime": 1, "valid": true, "version": 4}
        ],
        "folders": ["verdant"], "bin": [],
        "leek_ais": {"11": current_ai}
    })
}

/// Mounts a JSON answer for an endpoint and key.
pub async fn get(server: &MockServer, endpoint: &str, key: &str, body: Value) {
    Mock::given(method("GET"))
        .and(path(format!("/api/{endpoint}")))
        .and(header("authorization", format!("Bearer {key}").as_str()))
        .respond_with(ResponseTemplate::new(200).set_body_json(body))
        .mount(server)
        .await;
}

pub async fn env(extra: &str) -> Env {
    env_with(extra, false).await
}

pub async fn env_with(extra: &str, read_only: bool) -> Env {
    let server = MockServer::start().await;
    let game = include_str!("../fixtures/game-data.json");
    Mock::given(path("/api/data/get-all"))
        .respond_with(ResponseTemplate::new(200).set_body_string(game))
        .mount(&server)
        .await;
    get(
        &server,
        "farmer/get-from-token",
        "key-alpha",
        farmer_json(7, 1_000_000),
    )
    .await;
    get(
        &server,
        "farmer/get-from-token",
        "key-beta",
        farmer_json(8, 10),
    )
    .await;
    for key in ["key-alpha", "key-beta"] {
        get(
            &server,
            "ai/get-farmer-tree",
            key,
            tree_json("verdant/old.ls"),
        )
        .await;
        get(
            &server,
            &format!("leek/get-private/{LEEK}"),
            key,
            leek_json(&[], json!([]), json!([]), json!([])),
        )
        .await;
    }
    Mock::given(path("/api/market/get-item-templates"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"items": {
            "0": {"id": 49, "type": 3, "name": "potion_restat", "price": 500000, "crystals": 10,
                  "buyable": true, "buyable_crystals": true}
        }})))
        .mount(&server)
        .await;
    let dir = tempfile::tempdir().unwrap();
    let clock = Arc::new(ManualClock::new(T0));
    let secrets = Arc::new(MemoryStore::default());
    let manager = build(&server, &dir, &clock, &secrets, extra, read_only);
    Env {
        server,
        dir,
        clock,
        secrets,
        manager,
    }
}

/// A write endpoint that answers `{}` and must be called `times` times.
pub async fn expect_post(server: &MockServer, endpoint: &str, times: u64) {
    Mock::given(method("POST"))
        .and(path(format!("/api/{endpoint}")))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"ok": true})))
        .expect(times)
        .mount(server)
        .await;
}

/// Requests received for an endpoint: (authorization header, body).
pub async fn received(server: &MockServer, endpoint: &str) -> Vec<(String, String)> {
    server
        .received_requests()
        .await
        .unwrap()
        .into_iter()
        .filter(|r| r.url.path() == format!("/api/{endpoint}"))
        .map(|r| {
            let auth = r
                .headers
                .get("authorization")
                .and_then(|h| h.to_str().ok())
                .unwrap_or("")
                .to_owned();
            (auth, String::from_utf8_lossy(&r.body).into_owned())
        })
        .collect()
}

fn fight_entity(id: i32, name: &str, team: i32, farmer: i64, cell: u32) -> Value {
    json!({
        "id": id, "name": name, "type": 0, "team": team, "farmer": farmer, "level": 50,
        "summon": false, "cellPos": cell, "life": 800, "strength": 200, "wisdom": 0,
        "agility": 0, "resistance": 0, "science": 0, "magic": 0, "frequency": 110,
        "cores": 5, "ram": 8, "tp": 12, "mp": 4, "skin": 1, "hat": null,
        "equipment": {"weapons": [37], "chips": [1, 2],
                      "components": [{"template": 290}]}
    })
}

/// A finished farmer fight (fight reproduction tests): Sprout (farmer 7, account alpha)
/// against a rival (farmer 8 is account beta, whose leek 11 is also named Sprout).
pub fn fight_record(id: u64, rival_farmer: i64, rival_name: &str) -> Value {
    let bulb = json!({
        "id": 2, "name": "puny_bulb", "type": 1, "team": 1, "farmer": 7, "level": 50,
        "summon": true, "owner": 0, "cellPos": 101, "life": 100, "strength": 0,
        "wisdom": 0, "agility": 0, "resistance": 0, "science": 0, "magic": 0,
        "frequency": 0, "cores": 1, "ram": 6, "tp": 6, "mp": 3
    });
    let data = json!({
        "version": 1,
        "map": {"width": 18, "height": 18, "type": 2,
                "obstacles": {"35": 1, "122": 2, "200": 1}},
        "leeks": [
            fight_entity(0, "Sprout", 1, 7, 100),
            fight_entity(1, rival_name, 2, rival_farmer, 500),
            bulb
        ],
        "actions": [[0], [6, 1], [7, 0], [8, 0, 12, 4], [6, 2], [7, 1], [5, 1]],
        "dead": {"77": true}, "ops": {}
    });
    let rival = if rival_farmer == 8 { LEEK } else { 77 };
    let mut record = json!({
        "id": id, "type": 1, "context": 2, "status": 2, "seed": 4242, "winner": 1,
        "date": 1, "year": 2026, "tournament": -1, "views": 0, "starter": 7,
        "report": {"duration": 2, "win": 1}, "trophies": [], "comments": [],
        "farmers1": {"7": {"id": 7, "name": "Farmer7"}},
        "farmers2": {"9": {"id": rival_farmer, "name": "Rival"}}
    });
    record["leeks1"] = json!([{"id": LEEK, "name": "Sprout", "level": 50, "farmer": 7}]);
    record["leeks2"] =
        json!([{"id": rival, "name": rival_name, "level": 50, "farmer": rival_farmer}]);
    record["data"] = data;
    record
}
