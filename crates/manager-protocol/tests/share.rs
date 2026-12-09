//! Fight reproduction values round-trip in the core's JSON shapes.

use manager_protocol::{FightSource, JsonFill, ParamValue, ReproductionResult, Request};
use serde_json::json;

#[test]
fn reproduce_requests_round_trip() {
    let json = json!({
        "action": "fight.reproduce", "account": "a", "source": {"fight": 12},
        "explicit_map": false
    });
    let r: Request = serde_json::from_value(json.clone()).unwrap();
    assert_eq!(r.action(), "fight.reproduce");
    assert!(matches!(
        &r,
        Request::FightReproduce {
            source: FightSource::Fight(12),
            ai: None,
            ..
        }
    ));
    assert_eq!(serde_json::to_value(&r).unwrap(), json);
    let record = json!({"action": "fight.reproduce", "account": "a",
                        "source": {"record": "{}"}, "ai": "x.ls"});
    let r: Request = serde_json::from_value(record).unwrap();
    assert!(matches!(
        r,
        Request::FightReproduce {
            source: FightSource::Record(_),
            explicit_map: false,
            ..
        }
    ));
}

#[test]
fn json_parameters_show_their_fills() {
    let p = ParamValue::Json {
        value: json!({"type": 1, "map": null}),
        fills: vec![JsonFill {
            at: "/map".into(),
            call: 4,
            pointer: "/id".into(),
        }],
    };
    let v = serde_json::to_value(&p).unwrap();
    assert_eq!(
        v,
        json!({"json": {"value": {"type": 1, "map": null},
                        "fills": [{"at": "/map", "call": 4, "pointer": "/id"}]}})
    );
    let shown: serde_json::Value = serde_json::from_str(&p.to_string()).unwrap();
    assert_eq!(shown, json!({"type": 1, "map": "<call 5 /id>"}));
}

#[test]
fn results_round_trip() {
    let json = json!({
        "plan_id": "ab", "source_id": 1, "fight_id": 2,
        "url": "https://leekwars.com/fight/2", "finished": true,
        "comparison": {
            "a": {"id": 1, "seed": 3, "winner": 1, "duration": 4, "actions": 10},
            "b": {"id": 2, "seed": 3, "winner": 1, "duration": null, "actions": 9},
            "same_winner": true, "same_map": true, "map_differences": [],
            "leek_differences": [], "common_actions": 9, "identical": false,
            "divergence": {"index": 9, "turn": 4, "a": [5, 1], "b": null},
            "verdict": "same winner"
        }
    });
    let r: ReproductionResult = serde_json::from_value(json.clone()).unwrap();
    assert_eq!(serde_json::to_value(&r).unwrap(), json);
}
