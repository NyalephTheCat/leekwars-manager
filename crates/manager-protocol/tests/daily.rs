//! JSON shapes of the daily automation: garden fights, registrations, routines.

use manager_protocol::*;
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

fn round_trip<T: Serialize + DeserializeOwned + PartialEq + std::fmt::Debug>(json: Value) -> T {
    let value: T = serde_json::from_value(json.clone()).unwrap();
    assert_eq!(serde_json::to_value(&value).unwrap(), json);
    value
}

#[test]
fn requests() {
    let r: Request = round_trip(json!({"action": "garden.fight", "account": "main",
        "target": {"kind": "solo", "leek": 11}, "count": 3, "policy": "random", "pacing": "fast",
        "stop_on_level_up": false}));
    assert_eq!(r.action(), "garden.fight");
    let r: Request = round_trip(
        json!({"action": "garden.boss", "account": "main", "boss": 1,
        "participants": [11, 12], "count": 1, "min_win": 800, "pacing": "wait",
        "stop_on_level_up": true}),
    );
    assert_eq!(r.action(), "garden.boss");
    let r: Request = round_trip(json!({"action": "garden.buy_fights", "account": "main"}));
    assert_eq!(r.action(), "garden.buy_fights");
    let r: Request = round_trip(
        json!({"action": "leek.capital", "account": "main", "leek": 11, "stat": "life"}),
    );
    assert_eq!(r.action(), "leek.capital");
    let r: Request = round_trip(json!({"action": "tournament.register", "account": "main",
        "entrants": [{"kind": "leek", "leek": 11}, {"kind": "farmer"}, {"kind": "team", "composition": 5}]}));
    assert_eq!(r.action(), "tournament.register");
    let r: Request =
        round_trip(json!({"action": "br.unregister", "account": "main", "leeks": [11]}));
    assert_eq!(r.action(), "br.unregister");
    // The policy defaults to the weakest opponent.
    let r: Request = serde_json::from_value(json!({"action": "garden.fight", "account": "a",
        "target": {"kind": "farmer"}, "count": 1}))
    .unwrap();
    assert!(matches!(
        r,
        Request::GardenFight {
            policy: OpponentPolicy::Weakest,
            pacing: Pacing::Wait,
            ..
        }
    ));
}

#[test]
fn opponent_parameters_and_fight_costs() {
    let p: Param = round_trip(json!({"name": "target_id", "value": {"opponent":
        {"target": {"kind": "team", "composition": 5}, "policy": "predictor"}}}));
    assert_eq!(p.value.to_string(), "<opponent: predictor>");
    let c: Cost = round_trip(json!({"habs": 0, "crystals": 0, "potions": 0, "fights": 4}));
    assert_eq!(c.fights, 4);
    // Plans without fights keep their old shape.
    let c: Cost = round_trip(json!({"habs": 1, "crystals": 0, "potions": 0}));
    assert_eq!(c.fights, 0);
}

#[test]
fn daily_status_and_routines() {
    let _: DailyStatus = round_trip(json!({
        "account": "main", "farmer_id": 7, "fights": 40, "max_fights": 100,
        "team_fights": 0, "max_team_fights": 10, "br_fights": 10, "max_br_fights": 10,
        "farmer_fights_enabled": true, "team_fights_enabled": true, "br_enabled": true,
        "tournaments_enabled": true, "lwplus": false, "farmer_tournament": true,
        "leeks": [{"id": 11, "name": "Sprout", "level": 50, "talent": 100,
                   "tournament": false, "auto_br": null}],
        "compositions": [{"id": 5, "name": "C", "team_name": "T", "fights": 2, "talent": 9,
                          "level": 3, "tournament": true}],
        "reopt": [{"leek": 11, "leek_name": "Sprout", "reason": "level 50 → 51", "at": 3}],
        "loot_today": [{"account": "main", "template": 206, "name": "flower", "quantity": 2}],
        "drops_today": [{"account": "main", "template": 206, "name": "flower", "quantity": -1}]
    }));
    let _: Vec<Opponent> = round_trip(json!([{"id": 1, "name": "x", "level": 50, "talent": 3,
        "power": null, "leek_count": null, "fights": 0}]));
    let report: RoutineReport = round_trip(json!({
        "routine": "daily", "day": "2027-01-01", "dry_run": false, "unattended": true,
        "started_at": 1, "finished_at": 2,
        "steps": [{"index": 0, "action": "garden.fight", "label": "1 garden.fight",
            "items": [{"item": "0:main:solo:11", "account": "main", "title": "Start 3 solo garden fights",
                       "state": "executed", "plan_id": "ab", "preapproval": "fights", "fights": 3,
                       "message": null}],
            "error": null}],
        "totals": {"executed": 1, "failed": 0, "pending": 0, "would_run": 0, "needs_approval": 0,
                   "nothing": 0, "done": 0, "refused": 0, "errors": 0, "fights": 3, "harvested": 0},
        "level_ups": [{"account": "main", "leek": 11, "name": "Sprout", "from": 50, "to": 51}],
        "loot": [{"account": "main", "template": 206, "name": "flower", "quantity": 2}],
        "unlocks": [{"account": "main", "leek": 11, "leek_name": "Sprout", "reason": "new item magnum"}]
    }));
    assert_eq!(LootLine::text(&report.loot), "flower +2");
    assert_eq!(report.steps[0].items[0].state.as_str(), "executed");
    assert!(report.steps[0].distributions.is_empty());
    let step: StepReport = round_trip(json!({"index": 0, "action": "garden.fight",
        "label": "1 garden.fight", "items": [], "error": null,
        "distributions": [{"account": "main", "behavior": "balanced", "fights_left": 10,
            "keep": 1, "reserved": 2, "shares": [{"kind": "solo", "name": "Sprout", "level": 50, "fights": 4},
                                  {"kind": "farmer", "name": "Me", "fights": 5}],
            "note": "farmer fights are open"}]}));
    assert_eq!(
        step.distributions[0].shares_text(),
        "solo Sprout (L50) 4 · farmer Me 5"
    );
    let _: RoutineInfo = round_trip(json!({"name": "daily", "description": null,
        "steps": [{"index": 0, "action": "fights.harvest", "label": "1 fights.harvest", "summary": "accounts: all"}],
        "problems": [], "runs": [{"day": "2027-01-01", "started_at": 1, "finished_at": 2,
        "unattended": false, "totals": {"executed": 0, "failed": 0, "pending": 0, "would_run": 0,
        "needs_approval": 0, "nothing": 0, "done": 0, "refused": 0, "errors": 0, "fights": 0, "harvested": 3}}]}));
    let o: RunOptions = serde_json::from_value(json!({"dry_run": true})).unwrap();
    assert!(o.dry_run && !o.unattended && !o.force);
}

#[test]
fn reoptimisations() {
    let evidence = json!({"planner": "lab-loadout reoptimize", "proposal": "spend:life",
        "tier": "spend", "validated": true,
        "results": [{"kind": "solo", "phase": "validation", "elo": 30.5, "low": 2.0,
                     "high": 59.0, "pairs": 120, "verdict": "stronger"}],
        "fights": 4000, "seconds": 41, "pools": ["solo: 40 builds"], "notes": []});
    let r: Request = round_trip(
        json!({"action": "leek.capital", "account": "main", "leek": 11,
        "stat": "life", "evidence": evidence.clone()}),
    );
    assert!(matches!(r, Request::LeekCapital { evidence: Some(ref e), .. } if e.validated));
    let r: Request = round_trip(
        json!({"action": "loadout.apply", "account": "main", "leek": 11,
        "build": "level = 51", "build_name": "b", "evidence": evidence.clone()}),
    );
    assert_eq!(r.action(), "loadout.apply");
    let o: Optimization = round_trip(json!({"account": "main", "leek": 11,
        "leek_name": "MyLeek", "reasons": ["level 50 → 51"],
        "answer": {"change": null, "evidence": evidence,
                   "proposals": [{"label": "spend:life", "tier": "spend", "score": -3.5,
                                  "validated": false}]},
        "submitted": null, "message": "examined: no change beats the worn build"}));
    assert!(o.answer.change.is_none());
    let c: ProposedChange = round_trip(json!({"kind": "capital", "stat": "life"}));
    assert_eq!(
        c,
        ProposedChange::Capital {
            stat: "life".into()
        }
    );
    let q: OptimizeRequest = round_trip(json!({"tier": "restat", "dry_run": true}));
    assert!(q.dry_run);
    let line: ReoptLine = round_trip(json!({"leek": 11, "leek_name": "MyLeek",
        "reason": "level 50 → 51", "at": 3, "note": "examined: …"}));
    assert_eq!(line.note.as_deref(), Some("examined: …"));
}
