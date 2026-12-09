//! (De)serialisation of the protocol: the JSON shapes front-ends rely on.

use manager_protocol::*;
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

/// JSON → value → JSON is the identity.
fn round_trip<T: Serialize + DeserializeOwned + PartialEq + std::fmt::Debug>(json: Value) -> T {
    let value: T = serde_json::from_value(json.clone()).unwrap();
    assert_eq!(serde_json::to_value(&value).unwrap(), json);
    let again: T = serde_json::from_str(&serde_json::to_string(&value).unwrap()).unwrap();
    assert_eq!(again, value);
    value
}

fn plan_json() -> Value {
    json!({
        "id": "3fa2c1d0",
        "title": "Alter core #700 (25.0 % success, 60.0 % break)",
        "request": {"action": "forge.alter", "account": "main", "component": 700,
                    "alterations": [[1, 2]]},
        "action": "forge.alter",
        "accounts": ["main"],
        "created_at": 1_800_000_000,
        "expires_at": 1_800_000_900,
        "input_hash": "9c1e",
        "inputs": {"preview": {"probability": 0.25, "break_probability": 0.6}},
        "calls": [{
            "account": "main", "via": "key", "scope": "player", "method": "POST",
            "endpoint": "component/alter",
            "params": [{"name": "component_id", "value": {"text": "700"}},
                       {"name": "set_id", "value": {"from_call": {"call": 0, "pointer": "/set/id"}}}],
            "note": "alter core #700"
        }],
        "changes": [{"subject": "core #700 · breaks", "before": "-", "after": "60.0 %"}],
        "warnings": ["the component breaks with probability 60.0 %"],
        "cost": {"habs": 0, "crystals": 0, "potions": 0},
        "risks": [{"level": "danger", "kind": "break", "message": "breaks", "probability": 0.6}],
        "state": "pending",
        "saved": true,
        "preapproval": null
    })
}

#[test]
fn plans_round_trip() {
    let plan: Plan = round_trip(plan_json());
    assert_eq!(plan.risks[0].level, RiskLevel::Danger);
    assert!(plan.confirmable(1_800_000_900));
    assert!(!plan.confirmable(1_800_000_901));
    assert_eq!(
        plan.calls[0].params[1].value.to_string(),
        "<call 1 /set/id>"
    );
    let submitted: Submitted = round_trip(json!({"plan": plan_json(), "outcome": {
        "plan_id": "3fa2c1d0", "state": "executed",
        "results": [{"call": 0, "ok": true, "response": {"ok": true}, "error": null}],
        "preapproval": "deploy"
    }}));
    assert_eq!(submitted.outcome.unwrap().state, PlanState::Executed);
}

#[test]
fn plans_stored_before_titles_and_risks_still_read() {
    let mut old = plan_json();
    old.as_object_mut().unwrap().remove("title");
    old.as_object_mut().unwrap().remove("risks");
    let plan: Plan = serde_json::from_value(old).unwrap();
    assert!(plan.title.is_empty() && plan.risks.is_empty());
}

#[test]
fn requests_are_tagged_by_action() {
    for (json, action) in [
        (
            json!({"action": "ai.pull", "accounts": ["a", "b"], "folder": "ai", "rebase": false}),
            "ai.pull",
        ),
        (
            json!({"action": "ai.assign", "account": "a", "leek": 1, "ai_path": "ai/x.ls"}),
            "ai.assign",
        ),
        (
            json!({"action": "loadout.apply", "account": "a", "leek": 1, "build": "{}", "build_name": "b"}),
            "loadout.apply",
        ),
        (
            json!({"action": "leek.restat", "account": "a", "leek": 1}),
            "leek.restat",
        ),
        (
            json!({"action": "market.buy", "account": "a", "item": 49, "quantity": 1, "currency": "crystals"}),
            "market.buy",
        ),
        (
            json!({"action": "forge.alter", "account": "a", "component": 7, "alterations": [[3, 1]]}),
            "forge.alter",
        ),
        (
            json!({"action": "git.clone", "account": "a", "url": "https://x/y.git", "folder": "f"}),
            "git.clone",
        ),
        (
            json!({"action": "git.checkout", "account": "a", "folder": "f", "branch": "main"}),
            "git.checkout",
        ),
    ] {
        let r: Request = round_trip(json);
        assert_eq!(r.action(), action);
    }
    // `rebase` defaults to false.
    let r: Request =
        serde_json::from_value(json!({"action": "ai.pull", "accounts": [], "folder": "x"}))
            .unwrap();
    assert!(matches!(r, Request::AiPull { rebase: false, .. }));
    assert!(serde_json::from_value::<Request>(json!({"action": "farm.delete"})).is_err());
}

#[test]
fn reads_round_trip() {
    let _: AccountInfo = round_trip(
        json!({"name": "main", "has_key": true, "key_scope": "account",
        "session_opt_in": false, "login": null}),
    );
    let d: Dashboard = round_trip(json!({"read_only": true, "ai_folder": "ai", "accounts": [{
        "info": {"name": "main", "has_key": true, "key_scope": "player", "session_opt_in": true, "login": "Me"},
        "summary": {"name": "main", "farmer_id": 7, "farmer_name": "Farmer", "habs": 10, "crystals": 2,
            "leeks": [{"id": 11, "name": "Sprout", "level": 50, "capital": 0, "talent": 100, "ai_path": "ai/main.ls"}]},
        "health": {"account": "main", "folder": "ai", "present": true, "files": 3, "invalid": [],
            "leeks": [{"leek": 11, "name": "Sprout", "ai_path": "ai/main.ls", "in_folder": true}],
            "last_deploy": null},
        "error": null
    }]}));
    assert!(d.accounts[0].health.as_ref().unwrap().healthy());
    let inv: InventoryReport = round_trip(json!({"account": "main", "habs": 1, "crystals": 2,
        "stacks": [{"list": "potions", "inventory_id": 900, "template": 49, "name": "potion_restat",
                    "quantity": 2, "stats": null}],
        "equipped": {"37": 1}, "restat_potions": 2, "admin_restat_potions": 0, "alteration_items": 0}));
    assert_eq!(inv.equipped[&37], 1);
    let _: ForgePreview = round_trip(json!({"account": "main", "component": 700, "template": 290,
        "name": "core", "worn_by": null, "alterations": [[1, 2]], "fits": true, "success": 0.25,
        "breaks": 0.6, "rolls": [{"stat": "life", "current": "0", "points": "20"}],
        "max_break_percent": 25, "blocked": "too likely to break", "raw": {"fits": true}}));
    let _: HarvestReport = round_trip(json!({"dir": "/data/fights", "accounts":
        [{"account": "main", "seen": 3, "new": 1, "last_run": null}], "missing": 1, "queued": 0,
        "added": 0, "left": 1, "failed": []}));
    let _: LogEntry = round_trip(
        json!({"seq": 1, "at": 5, "plan_id": "x", "action": "ai.pull",
        "accounts": ["a"], "event": "planned", "detail": {"calls": 1}, "habs": 0, "crystals": 0}),
    );
}

#[test]
fn errors_and_secrets() {
    let e: ApiError = round_trip(json!({"kind": "two_factor_required", "message": "code"}));
    assert_eq!(e.kind, ErrorKind::TwoFactorRequired);
    let login = LoginRequest {
        login: Some("Me".into()),
        password: "hunter2".into(),
        code: Some("123456".into()),
    };
    let debug = format!("{login:?}");
    assert!(!debug.contains("hunter2") && !debug.contains("123456"));
    let exchange = ExchangeResponse { key: "k3y".into() };
    assert!(!format!("{exchange:?}").contains("k3y"));
    let login: LoginRequest = serde_json::from_value(json!({"password": "p"})).unwrap();
    assert!(login.login.is_none() && login.code.is_none());
}
