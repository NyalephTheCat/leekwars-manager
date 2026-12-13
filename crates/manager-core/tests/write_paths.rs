//! Every write path against the mock site: the exact calls, the credential each one uses,
//! and the refusals. Nothing here talks to leekwars.com.

mod common;

use common::*;
use leekwars_data::Stat;
use manager_core::secrets::SecretStore;
use manager_core::{Currency, Error, PlanState, Request, Zeroizing};
use serde_json::json;
use wiremock::matchers::{body_string, header, method, path};
use wiremock::{Mock, ResponseTemplate};

const SESSION: &str = "[accounts.alpha]\nsession = true\nlogin = \"Alpha\"";

async fn run(e: &Env, request: Request) -> manager_core::Plan {
    let plan = e.manager.plan(request).await.unwrap();
    let outcome = e.manager.confirm(&plan.id).await.unwrap();
    assert_eq!(outcome.state, PlanState::Executed, "{outcome:?}");
    plan
}

#[tokio::test]
async fn ai_pull_on_every_account() {
    let e = env("").await;
    expect_post(&e.server, "git/pull", 2).await;
    let plan = run(
        &e,
        Request::AiPull {
            accounts: vec!["alpha".into(), "beta".into()],
            folder: "verdant".into(),
            rebase: false,
        },
    )
    .await;
    assert_eq!(plan.changes.len(), 2);
    let sent = received(&e.server, "git/pull").await;
    assert_eq!(
        sent,
        [
            (
                "Bearer key-alpha".into(),
                "folder=verdant&rebase=false".into()
            ),
            (
                "Bearer key-beta".into(),
                "folder=verdant&rebase=false".into()
            ),
        ]
    );
    // A folder the account does not have.
    let err = e
        .manager
        .plan(Request::AiPull {
            accounts: vec!["alpha".into()],
            folder: "missing".into(),
            rebase: false,
        })
        .await
        .unwrap_err();
    assert!(matches!(err, Error::Refused(_)));
}

#[tokio::test]
async fn ai_assign_nothing_to_do_when_already_set() {
    let e = env("").await;
    expect_post(&e.server, "leek/set-ai", 0).await;
    let plan = e
        .manager
        .plan(Request::AiAssign {
            account: "alpha".into(),
            leek: LEEK,
            ai_path: "verdant/old.ls".into(),
        })
        .await
        .unwrap();
    assert!(plan.calls.is_empty());
    let err = e
        .manager
        .plan(Request::AiAssign {
            account: "alpha".into(),
            leek: LEEK,
            ai_path: "verdant/nope.ls".into(),
        })
        .await
        .unwrap_err();
    assert!(matches!(err, Error::Refused(_)));
}

#[tokio::test]
async fn ai_status_compares_files() {
    let e = env("").await;
    Mock::given(method("POST"))
        .and(path("/api/ai/read-many"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "files": [{"path": "verdant/main.ls", "code": "return 1;\r\n"}],
            "skipped": [], "remaining": []
        })))
        .mount(&e.server)
        .await;
    let local = e.dir.path().join("tree");
    std::fs::create_dir_all(local.join(".git")).unwrap();
    std::fs::write(local.join("main.ls"), "return 1;\n").unwrap();
    std::fs::write(local.join("extra.ls"), "x").unwrap();
    std::fs::write(local.join(".git/HEAD"), "x").unwrap();
    let status = e
        .manager
        .ai_status(&["alpha".into()], "verdant", &local)
        .await
        .unwrap();
    assert_eq!(status[0].same, 1);
    assert_eq!(status[0].only_local, ["extra.ls"]);
    assert_eq!(status[0].only_remote, ["old.ls"]);
    assert!(!status[0].in_sync());
}

#[tokio::test]
async fn restat_uses_the_admin_potion_first() {
    let e = env("").await;
    let mut leek = leek_json(&[(Stat::Strength, 10)], json!([]), json!([]), json!([]));
    leek["capital"] = json!(0);
    Mock::given(path(format!("/api/leek/get-private/{LEEK}")))
        .respond_with(ResponseTemplate::new(200).set_body_json(leek))
        .with_priority(1)
        .mount(&e.server)
        .await;
    expect_post(&e.server, "leek/use-potion", 1).await;
    let plan = run(
        &e,
        Request::Restat {
            account: "alpha".into(),
            leek: LEEK,
        },
    )
    .await;
    assert_eq!(plan.cost.potions, 1);
    let sent = received(&e.server, "leek/use-potion").await;
    assert_eq!(
        sent[0],
        ("Bearer key-alpha".into(), "leek_id=11&potion_id=901".into())
    );
}

#[tokio::test]
async fn restat_needs_an_account_key_or_a_session() {
    let e = env("[accounts.alpha]\nkey_scope = \"player\"").await;
    let mut leek = leek_json(&[], json!([]), json!([]), json!([]));
    leek["capital"] = json!(0);
    Mock::given(path(format!("/api/leek/get-private/{LEEK}")))
        .respond_with(ResponseTemplate::new(200).set_body_json(leek))
        .with_priority(1)
        .mount(&e.server)
        .await;
    let err = e
        .manager
        .plan(Request::Restat {
            account: "alpha".into(),
            leek: LEEK,
        })
        .await
        .unwrap_err();
    let text = err.to_string();
    assert!(matches!(err, Error::NeedsScope { .. }));
    assert!(text.contains("an `account` key"), "{text}");
    // Nothing spent: unspent capital only.
    let e = env("").await;
    let err = e
        .manager
        .plan(Request::Restat {
            account: "alpha".into(),
            leek: LEEK,
        })
        .await
        .unwrap_err();
    assert!(matches!(err, Error::Refused(_)));
}

#[tokio::test]
async fn market_buy_with_habs_uses_the_key() {
    let e = env("").await;
    expect_post(&e.server, "market/buy-habs-quantity", 1).await;
    let plan = run(
        &e,
        Request::MarketBuy {
            account: "alpha".into(),
            item: 49,
            quantity: 2,
            currency: Currency::Habs,
        },
    )
    .await;
    assert_eq!(plan.cost.habs, 1_000_000);
    assert_eq!(plan.changes[0].after, "0");
    assert_eq!(plan.changes[1].before, "2");
    assert_eq!(plan.changes[1].after, "4");
    let sent = received(&e.server, "market/buy-habs-quantity").await;
    assert_eq!(
        sent[0],
        ("Bearer key-alpha".into(), "item_id=49&quantity=2".into())
    );
    // Not affordable.
    let err = e
        .manager
        .plan(Request::MarketBuy {
            account: "beta".into(),
            item: 49,
            quantity: 1,
            currency: Currency::Habs,
        })
        .await
        .unwrap_err();
    assert!(matches!(err, Error::Refused(_)));
}

#[tokio::test]
async fn market_buy_with_crystals_needs_a_session() {
    let e = env(SESSION).await;
    let err = e
        .manager
        .plan(Request::MarketBuy {
            account: "alpha".into(),
            item: 49,
            quantity: 1,
            currency: Currency::Crystals,
        })
        .await
        .unwrap_err();
    assert!(err.to_string().contains("lw session login"), "{err}");
    e.secrets.set("alpha", "sess-alpha").unwrap();
    expect_post(&e.server, "market/buy-crystals-quantity", 1).await;
    let plan = run(
        &e,
        Request::MarketBuy {
            account: "alpha".into(),
            item: 49,
            quantity: 1,
            currency: Currency::Crystals,
        },
    )
    .await;
    assert_eq!(plan.cost.crystals, 10);
    let sent = received(&e.server, "market/buy-crystals-quantity").await;
    assert_eq!(
        sent[0],
        ("Bearer sess-alpha".into(), "item_id=49&quantity=1".into())
    );
}

#[tokio::test]
async fn forge_alter_carries_the_preview() {
    // A cap above the preview's 60 % break probability.
    let e = env("[forge]\nmax_break_percent = 70").await;
    Mock::given(method("POST"))
        .and(path("/api/component/alteration-preview"))
        .and(body_string(
            "component_id=700&alterations=%7B%221%22%3A2%7D",
        ))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "rolls": {"life": {"points": 20}}, "probability": 0.25,
            "break_probability": 0.6, "fits": true
        })))
        .mount(&e.server)
        .await;
    expect_post(&e.server, "component/alter", 1).await;
    let plan = run(
        &e,
        Request::ForgeAlter {
            account: "alpha".into(),
            component: 700,
            alterations: [(1u16, 2u32)].into_iter().collect(),
        },
    )
    .await;
    let changes: Vec<String> = plan
        .changes
        .iter()
        .map(|c| format!("{}={}", c.subject, c.after))
        .collect();
    assert!(
        changes.iter().any(|c| c.ends_with("success=25.0 %")),
        "{changes:?}"
    );
    assert!(changes.iter().any(|c| c.ends_with("breaks=60.0 %")));
    assert!(changes.iter().any(|c| c.contains("vitamin_d=3")));
    assert!(plan.warnings.iter().any(|w| w.contains("breaks")));
    assert!(plan.title.starts_with("Alter "), "{}", plan.title);
    assert!(
        plan.risks
            .iter()
            .any(|r| r.kind == "break" && r.probability == Some(0.6))
    );
    let sent = received(&e.server, "component/alter").await;
    assert_eq!(sent[0].1, "component_id=700&alterations=%7B%221%22%3A2%7D");
}

#[tokio::test]
async fn forge_refuses_above_the_break_cap_and_previews() {
    let e = env("").await;
    Mock::given(method("POST"))
        .and(path("/api/component/alteration-preview"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "rolls": {"life": {"points": 20}}, "probability": 0.25,
            "break_probability": 0.6, "fits": true
        })))
        .mount(&e.server)
        .await;
    expect_post(&e.server, "component/alter", 0).await;
    // The default cap (2 %) is below the 60 % break probability.
    let err = e
        .manager
        .plan(Request::ForgeAlter {
            account: "alpha".into(),
            component: 700,
            alterations: vec![(1, 2)],
        })
        .await
        .unwrap_err();
    assert!(
        matches!(&err, Error::Refused(m) if m.contains("above the cap of 2 %")),
        "{err}"
    );
    let preview = e
        .manager
        .forge_preview("alpha", 700, &[(1, 1), (1, 1)])
        .await
        .unwrap();
    assert_eq!(preview.alterations, [(1, 2)]);
    assert_eq!(preview.breaks, Some(0.6));
    assert_eq!(preview.success, Some(0.25));
    assert!(preview.fits);
    assert!(preview.blocked.is_some());
    assert_eq!(preview.rolls[0].stat, "life");
    let catalog = e.manager.forge_catalog("alpha").await.unwrap();
    assert_eq!(catalog.components[0].inventory_id, 700);
    assert_eq!(catalog.max_break_percent, 2);
    assert!(catalog.alterations.iter().any(|a| a.owned == 5));
}

#[tokio::test]
async fn forge_refuses_what_does_not_fit_or_is_not_owned() {
    let e = env("").await;
    Mock::given(method("POST"))
        .and(path("/api/component/alteration-preview"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "rolls": {}, "probability": 0.0, "break_probability": 1.0, "fits": false
        })))
        .mount(&e.server)
        .await;
    expect_post(&e.server, "component/alter", 0).await;
    let alter = |n: u32| Request::ForgeAlter {
        account: "alpha".into(),
        component: 700,
        alterations: [(1u16, n)].into_iter().collect(),
    };
    for n in [1, 6, 9] {
        // 1: does not fit; 6: only 5 owned; 9: over 8 per attempt.
        let err = e.manager.plan(alter(n)).await.unwrap_err();
        assert!(matches!(err, Error::Refused(_)), "{n}: {err}");
    }
}

#[tokio::test]
async fn git_clone_and_checkout_go_through_the_session() {
    let e = env(SESSION).await;
    let clone = Request::GitClone {
        account: "alpha".into(),
        url: "https://github.com/o/r.git".into(),
        folder: "fresh".into(),
    };
    assert!(matches!(
        e.manager.plan(clone.clone()).await.unwrap_err(),
        Error::NeedsScope { .. }
    ));
    e.secrets.set("alpha", "sess-alpha").unwrap();
    expect_post(&e.server, "git/clone", 1).await;
    run(&e, clone).await;
    let sent = received(&e.server, "git/clone").await;
    assert_eq!(
        sent[0],
        (
            "Bearer sess-alpha".into(),
            "url=https%3A%2F%2Fgithub.com%2Fo%2Fr.git&folder=fresh".into()
        )
    );
    for (url, folder) in [
        ("https://tok:x@github.com/o/r.git", "fresh2"),
        ("git@github.com:o/r.git", "fresh2"),
        ("https://github.com/o/r.git", "verdant"),
    ] {
        let err = e
            .manager
            .plan(Request::GitClone {
                account: "alpha".into(),
                url: url.into(),
                folder: folder.into(),
            })
            .await
            .unwrap_err();
        assert!(matches!(err, Error::Refused(_)), "{url}");
    }

    Mock::given(method("POST"))
        .and(path("/api/git/branches"))
        .and(header("authorization", "Bearer sess-alpha"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "branches": ["main", "dev"], "remote_branches": ["origin/main", "origin/dev"],
            "current": "main"
        })))
        .mount(&e.server)
        .await;
    expect_post(&e.server, "git/checkout", 1).await;
    let plan = run(
        &e,
        Request::GitCheckout {
            account: "alpha".into(),
            folder: "verdant".into(),
            branch: "dev".into(),
        },
    )
    .await;
    assert_eq!(plan.changes[0].before, "main");
    let sent = received(&e.server, "git/checkout").await;
    assert_eq!(
        sent[0],
        (
            "Bearer sess-alpha".into(),
            "folder=verdant&branch=dev".into()
        )
    );
    let err = e
        .manager
        .plan(Request::GitCheckout {
            account: "alpha".into(),
            folder: "verdant".into(),
            branch: "nope".into(),
        })
        .await
        .unwrap_err();
    assert!(matches!(err, Error::Refused(_)));
}

#[tokio::test]
async fn session_login_status_logout() {
    let e = env(SESSION).await;
    Mock::given(method("POST"))
        .and(path("/api/farmer/login-token"))
        .and(body_string("login=Alpha&password=pw"))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(json!({"error": "two_factor_required"})),
        )
        .mount(&e.server)
        .await;
    Mock::given(method("POST"))
        .and(path("/api/farmer/login-token"))
        .and(body_string("login=Alpha&password=pw&code=123456"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "farmer": {"id": 7, "name": "Farmer7"}, "token": "sess-new"
        })))
        .mount(&e.server)
        .await;
    get(
        &e.server,
        "farmer/get-from-token",
        "sess-new",
        farmer_json(7, 1),
    )
    .await;
    Mock::given(method("POST"))
        .and(path("/api/farmer/disconnect"))
        .and(header("authorization", "Bearer sess-new"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({})))
        .expect(1)
        .mount(&e.server)
        .await;
    let pw = || Zeroizing::new("pw".to_owned());
    let err = e
        .manager
        .session_login("alpha", None, pw(), None)
        .await
        .unwrap_err();
    assert!(matches!(err, Error::TwoFactorRequired));
    assert_eq!(e.secrets.get("alpha").unwrap(), None);
    let status = e
        .manager
        .session_login("alpha", None, pw(), Some("123456"))
        .await
        .unwrap();
    assert!(status.stored);
    assert_eq!(e.secrets.get("alpha").unwrap().as_deref(), Some("sess-new"));
    let status = e.manager.session_status("alpha").await.unwrap();
    assert_eq!(status.valid, Some(true));
    assert_eq!(status.farmer.as_deref(), Some("Farmer7"));
    let status = e.manager.session_logout("alpha").await.unwrap();
    assert!(!status.stored);
    assert_eq!(e.secrets.get("alpha").unwrap(), None);
    // Accounts that did not opt in cannot log in.
    let err = e
        .manager
        .session_login("beta", Some("Beta"), pw(), None)
        .await
        .unwrap_err();
    assert!(matches!(err, Error::Config(_)));
}

#[tokio::test]
async fn a_session_of_another_farmer_is_not_stored() {
    let e = env(SESSION).await;
    Mock::given(method("POST"))
        .and(path("/api/farmer/login-token"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "farmer": {"id": 99}, "token": "sess-other"
        })))
        .mount(&e.server)
        .await;
    Mock::given(method("POST"))
        .and(path("/api/farmer/disconnect"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({})))
        .expect(1)
        .mount(&e.server)
        .await;
    let err = e
        .manager
        .session_login("alpha", None, Zeroizing::new("pw".into()), None)
        .await
        .unwrap_err();
    assert!(matches!(err, Error::Refused(_)));
    assert_eq!(e.secrets.get("alpha").unwrap(), None);
}

#[tokio::test]
async fn read_only_blocks_session_changes() {
    let e = env_with(SESSION, true).await;
    let err = e
        .manager
        .session_login("alpha", None, Zeroizing::new("pw".into()), None)
        .await
        .unwrap_err();
    assert!(matches!(err, Error::ReadOnly(_)));
    assert!(matches!(
        e.manager.session_logout("alpha").await.unwrap_err(),
        Error::ReadOnly(_)
    ));
}

#[tokio::test]
async fn inventory_counts_potions_and_alterations() {
    let e = env("").await;
    let inv = e.manager.inventory("alpha", false).await.unwrap();
    assert_eq!(inv.restat_potions, 2);
    assert_eq!(inv.admin_restat_potions, 1);
    assert_eq!(inv.alteration_items, 5);
    let lab = inv.to_lab_json();
    assert_eq!(lab["items"]["58"], 1);
    assert_eq!(lab["items"]["530"], 5);
    assert_eq!(lab["habs"], 1_000_000);
    assert!(inv.stacks.iter().any(|s| s.name == "potion_restat_admin"));
}

#[tokio::test]
async fn harvest_adds_missing_fights_to_the_corpus() {
    let e = env("").await;
    Mock::given(path("/api/history/get-farmer-history/7"))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(json!({"entity": {}, "fights": [
                {"id": 100, "status": 2}, {"id": 101, "status": 1}
            ]})),
        )
        .mount(&e.server)
        .await;
    Mock::given(path(format!("/api/history/get-leek-history/{LEEK}")))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(json!({"entity": {}, "fights": [
                {"id": 100, "status": 2}, {"id": 102, "status": 2}, {"id": 50, "status": 2}
            ]})),
        )
        .mount(&e.server)
        .await;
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
    std::fs::create_dir_all(dir.join("sets")).unwrap();
    std::fs::write(dir.join("sets/ladder.ids"), "50\n").unwrap();
    let ro = e.reopen("", true);
    let dry = ro
        .harvest_fights(&["alpha".into()], Some(&dir), 10)
        .await
        .unwrap();
    assert_eq!((dry.missing, dry.added), (2, 0));
    assert!(!dir.join("2026-12.jsonl.zst").exists());
    let report = e
        .manager
        .harvest_fights(&["alpha".into()], Some(&dir), 10)
        .await
        .unwrap();
    assert_eq!(report.accounts[0].seen, 3);
    assert_eq!(report.accounts[0].new, 2);
    assert_eq!(report.added, 2);
    let corpus = leekwars_fightlog::corpus::Corpus::new(&dir);
    assert_eq!(corpus.raw_records().unwrap().count(), 2);
    assert_eq!(
        corpus.set("mine").unwrap().into_iter().collect::<Vec<_>>(),
        [50, 100, 102]
    );
}

#[cfg(feature = "lab")]
mod loadouts {
    use super::*;
    use serde_json::Value;

    const BUILD: &str = r#"
        name = "starter"
        level = 50
        weapons = ["weapon_pistol"]
        chips = ["chip_shock"]
        [capital]
        strength = 20
    "#;

    fn apply(build: &str) -> Request {
        Request::LoadoutApply {
            account: "alpha".into(),
            leek: LEEK,
            build: build.into(),
            build_name: "starter".into(),
            evidence: None,
        }
    }

    async fn mount_create(e: &Env) {
        Mock::given(method("POST"))
            .and(path("/api/loadout/create"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"set": {"id": 77}})))
            .expect(1)
            .mount(&e.server)
            .await;
        expect_post(&e.server, "loadout/apply", 1).await;
    }

    #[tokio::test]
    async fn apply_a_build_without_restat() {
        let e = env("").await;
        mount_create(&e).await;
        let plan = run(&e, apply(BUILD)).await;
        assert_eq!(plan.calls.len(), 2);
        assert_eq!(plan.cost.potions, 0);
        assert!(
            plan.changes
                .iter()
                .any(|c| c.subject.ends_with("strength capital") && c.after == "20")
        );
        let create = received(&e.server, "loadout/create").await;
        assert!(create[0].1.contains("weapons=%5B37%5D"), "{}", create[0].1);
        assert!(create[0].1.contains("chips=%5B1%5D"));
        assert!(create[0].1.contains("stats=%7B%22strength%22%3A20%7D"));
        let sent = received(&e.server, "loadout/apply").await;
        assert_eq!(
            sent[0],
            (
                "Bearer key-alpha".into(),
                "set_id=77&leek_id=11&use_restat=false".into()
            )
        );
    }

    /// The leek already has the build's capital (strength 20 = 40 points): only the items
    /// differ, which must still be applied (the check once compared the capital alone).
    async fn mount_leek(e: &Env, weapons: Value, chips: Value) {
        Mock::given(path(format!("/api/leek/get-private/{LEEK}")))
            .respond_with(ResponseTemplate::new(200).set_body_json(leek_json(
                &[(Stat::Strength, 40)],
                weapons,
                chips,
                json!([]),
            )))
            .with_priority(1)
            .mount(&e.server)
            .await;
    }

    #[tokio::test]
    async fn apply_an_items_only_change() {
        let e = env("").await;
        mount_leek(&e, json!([]), json!([])).await;
        mount_create(&e).await;
        let plan = run(&e, apply(BUILD)).await;
        assert_eq!(plan.calls.len(), 2, "{:?}", plan.warnings);
        assert_eq!(plan.cost.potions, 0);
        assert!(plan.changes.iter().any(|c| c.subject.ends_with("weapon")));
        assert!(!plan.changes.iter().any(|c| c.subject.contains("capital")));
    }

    #[tokio::test]
    async fn nothing_to_do_when_the_build_is_worn() {
        let e = env("").await;
        mount_leek(
            &e,
            json!([{"id": 500, "template": 37}]),
            json!([{"id": 501, "template": 1}]),
        )
        .await;
        let plan = e.manager.plan(apply(BUILD)).await.unwrap();
        assert!(plan.calls.is_empty(), "{:?}", plan.changes);
        assert!(plan.warnings.iter().any(|w| w.contains("nothing to do")));
    }

    #[tokio::test]
    async fn apply_with_restat_when_capital_moves() {
        let e = env("").await;
        // The leek has 100 points of agility bought; the build puts nothing there.
        Mock::given(path(format!("/api/leek/get-private/{LEEK}")))
            .respond_with(ResponseTemplate::new(200).set_body_json(leek_json(
                &[(Stat::Agility, 100)],
                json!([]),
                json!([]),
                json!([]),
            )))
            .with_priority(1)
            .mount(&e.server)
            .await;
        mount_create(&e).await;
        let plan = run(&e, apply(BUILD)).await;
        assert_eq!(plan.cost.potions, 1);
        assert!(
            plan.changes
                .iter()
                .any(|c| c.subject.contains("restat potions"))
        );
        let sent = received(&e.server, "loadout/apply").await;
        assert!(sent[0].1.ends_with("use_restat=true"));
    }

    #[tokio::test]
    async fn official_builds_and_rule_violations() {
        let e = env("").await;
        let official = json!({
            "type": "leek-wars-loadout", "version": 1, "name": "o",
            "weapons": ["weapon_pistol"], "forgotten_weapons": [], "chips": ["chip_shock"],
            "components": [], "stats": {"strength": 20}
        })
        .to_string();
        let plan = e.manager.plan(apply(&official)).await.unwrap();
        assert_eq!(plan.calls.len(), 2);
        // Three weapons at level 50 (two slots) break the rules.
        let too_many = BUILD.replace(
            r#"weapons = ["weapon_pistol"]"#,
            r#"weapons = ["weapon_pistol", "weapon_machine_gun", "weapon_shotgun"]"#,
        );
        let err = e.manager.plan(apply(&too_many)).await.unwrap_err();
        assert!(matches!(err, Error::Refused(_)), "{err}");
        // Not owned.
        let unowned = BUILD.replace("weapon_pistol", "weapon_machine_gun");
        let err = e.manager.plan(apply(&unowned)).await.unwrap_err();
        assert!(err.to_string().contains("cannot equip"), "{err}");
    }
}
