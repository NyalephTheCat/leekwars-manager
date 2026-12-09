//! Plan → confirm semantics: execute once, hash mismatch, expiry, read-only, discard,
//! pre-approvals, failures, no secrets in plans or logs.

mod common;

use common::*;
use manager_core::{Error, PlanState, Request};
use serde_json::json;
use wiremock::matchers::{header, method, path};
use wiremock::{Mock, ResponseTemplate};

fn assign() -> Request {
    Request::AiAssign {
        account: "alpha".into(),
        leek: LEEK,
        ai_path: "verdant/main.ls".into(),
    }
}

#[tokio::test]
async fn confirm_executes_once() {
    let e = env("").await;
    expect_post(&e.server, "leek/set-ai", 1).await;
    let plan = e.manager.plan(assign()).await.unwrap();
    assert!(plan.saved);
    assert_eq!(plan.state, PlanState::Pending);
    assert_eq!(plan.calls.len(), 1);
    assert_eq!(plan.calls[0].endpoint, "leek/set-ai");
    assert_eq!(plan.changes[0].before, "verdant/old.ls");
    assert_eq!(plan.expires_at - plan.created_at, 15 * 60);
    assert_eq!(e.manager.plans(false).unwrap().len(), 1);

    let outcome = e.manager.confirm(&plan.id).await.unwrap();
    assert_eq!(outcome.state, PlanState::Executed);
    let sent = received(&e.server, "leek/set-ai").await;
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].0, "Bearer key-alpha");
    assert_eq!(sent[0].1, "leek_id=11&ai_path=verdant%2Fmain.ls");

    let again = e.manager.confirm(&plan.id).await.unwrap_err();
    assert!(matches!(
        again,
        Error::PlanNotPending {
            state: PlanState::Executed,
            ..
        }
    ));
    assert!(e.manager.plans(false).unwrap().is_empty());
    let events: Vec<String> = e
        .manager
        .history(10)
        .unwrap()
        .into_iter()
        .map(|l| l.event)
        .collect();
    assert_eq!(events, ["executed", "planned"]);
}

#[tokio::test]
async fn changed_account_makes_the_plan_stale() {
    let e = env("").await;
    expect_post(&e.server, "leek/set-ai", 0).await;
    let plan = e.manager.plan(assign()).await.unwrap();
    // Someone changes the leek's AI on the site before the confirmation.
    Mock::given(method("GET"))
        .and(path("/api/ai/get-farmer-tree"))
        .and(header("authorization", "Bearer key-alpha"))
        .respond_with(ResponseTemplate::new(200).set_body_json(tree_json("verdant/other.ls")))
        .with_priority(1)
        .mount(&e.server)
        .await;
    let err = e.manager.confirm(&plan.id).await.unwrap_err();
    assert!(matches!(err, Error::PlanStale { .. }), "{err}");
    assert_eq!(
        e.manager.plan_by_id(&plan.id).unwrap().state,
        PlanState::Stale
    );
    // Stale plans never run, even if the account changes back.
    let err = e.manager.confirm(&plan.id).await.unwrap_err();
    assert!(matches!(err, Error::PlanNotPending { .. }));
}

#[tokio::test]
async fn plans_expire_after_fifteen_minutes() {
    let e = env("").await;
    expect_post(&e.server, "leek/set-ai", 0).await;
    let plan = e.manager.plan(assign()).await.unwrap();
    e.clock.advance(15 * 60 + 1);
    let err = e.manager.confirm(&plan.id).await.unwrap_err();
    assert!(matches!(err, Error::PlanExpired(_)));
    assert_eq!(
        e.manager.plan_by_id(&plan.id).unwrap().state,
        PlanState::Expired
    );
}

#[tokio::test]
async fn listing_marks_expired_plans() {
    let e = env("").await;
    e.manager.plan(assign()).await.unwrap();
    e.clock.advance(15 * 60 + 1);
    assert!(e.manager.plans(false).unwrap().is_empty());
    assert_eq!(e.manager.plans(true).unwrap()[0].state, PlanState::Expired);
}

#[tokio::test]
async fn read_only_plans_are_dry_runs_and_nothing_is_written() {
    let e = env_with("", true).await;
    expect_post(&e.server, "leek/set-ai", 0).await;
    assert!(e.manager.is_read_only());
    let plan = e.manager.plan(assign()).await.unwrap();
    assert!(!plan.saved);
    assert!(plan.id.starts_with("dry-"));
    assert_eq!(plan.calls.len(), 1);
    let err = e.manager.confirm(&plan.id).await.unwrap_err();
    assert!(matches!(err, Error::ReadOnly(_)));
    assert!(matches!(
        e.manager.discard(&plan.id).unwrap_err(),
        Error::ReadOnly(_)
    ));
    // No database, no cache: nothing local was written.
    assert!(!e.manager.paths().db_file().exists());
    assert!(!e.manager.paths().data_dir.exists());
}

#[tokio::test]
async fn read_only_cannot_confirm_a_saved_plan() {
    let e = env("").await;
    expect_post(&e.server, "leek/set-ai", 0).await;
    let plan = e.manager.plan(assign()).await.unwrap();
    let ro = e.reopen("read_only = true", false);
    assert!(ro.is_read_only());
    assert_eq!(ro.plans(false).unwrap().len(), 1);
    assert!(matches!(
        ro.confirm(&plan.id).await.unwrap_err(),
        Error::ReadOnly(_)
    ));
    assert_eq!(
        e.manager.plan_by_id(&plan.id).unwrap().state,
        PlanState::Pending
    );
}

#[tokio::test]
async fn discarded_plans_do_not_run() {
    let e = env("").await;
    expect_post(&e.server, "leek/set-ai", 0).await;
    let plan = e.manager.plan(assign()).await.unwrap();
    e.manager.discard(&plan.id).unwrap();
    assert!(matches!(
        e.manager.confirm(&plan.id).await.unwrap_err(),
        Error::PlanNotPending {
            state: PlanState::Discarded,
            ..
        }
    ));
    assert!(matches!(
        e.manager.confirm("nope").await.unwrap_err(),
        Error::UnknownPlan(_)
    ));
}

#[tokio::test]
async fn preapproved_actions_run_within_their_limits() {
    let e = env(r#"
        [[preapproved]]
        name = "deploy"
        action = "ai.pull"
        accounts = ["*"]
        max_per_day = 1
        "#)
    .await;
    expect_post(&e.server, "git/pull", 2).await;
    let pull = Request::AiPull {
        accounts: vec!["alpha".into(), "beta".into()],
        folder: "verdant".into(),
        rebase: false,
    };
    let first = e.manager.submit(pull.clone()).await.unwrap();
    assert_eq!(first.plan.preapproval.as_deref(), Some("deploy"));
    let outcome = first.outcome.unwrap();
    assert_eq!(outcome.state, PlanState::Executed);
    assert_eq!(outcome.preapproval.as_deref(), Some("deploy"));
    assert_eq!(first.plan.state, PlanState::Executed);
    // The daily limit is reached: the next one waits for a confirmation.
    let second = e.manager.submit(pull).await.unwrap();
    assert!(second.plan.preapproval.is_none());
    assert!(second.outcome.is_none());
    assert_eq!(second.plan.state, PlanState::Pending);
    // Not covered: another action type.
    let other = e.manager.submit(assign()).await.unwrap();
    assert!(other.outcome.is_none());
}

#[tokio::test]
async fn preapprovals_do_not_spend_unless_they_say_so() {
    let e = env(r#"
        [[preapproved]]
        name = "potions"
        action = "market.buy"
        accounts = ["alpha"]
        "#)
    .await;
    expect_post(&e.server, "market/buy-habs-quantity", 0).await;
    let s = e
        .manager
        .submit(Request::MarketBuy {
            account: "alpha".into(),
            item: 49,
            quantity: 1,
            currency: manager_core::Currency::Habs,
        })
        .await
        .unwrap();
    assert!(s.outcome.is_none(), "max_habs defaults to 0");
}

#[tokio::test]
async fn a_failed_call_stops_the_plan_and_it_never_reruns() {
    let e = env("").await;
    Mock::given(method("POST"))
        .and(path("/api/git/pull"))
        .and(header("authorization", "Bearer key-alpha"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"error": "git_error"})))
        .expect(1)
        .mount(&e.server)
        .await;
    Mock::given(method("POST"))
        .and(path("/api/git/pull"))
        .and(header("authorization", "Bearer key-beta"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"ok": true})))
        .expect(0)
        .mount(&e.server)
        .await;
    let plan = e
        .manager
        .plan(Request::AiPull {
            accounts: vec!["beta".into(), "alpha".into()],
            folder: "/verdant/".into(),
            rebase: false,
        })
        .await
        .unwrap();
    // Accounts are sorted: alpha first.
    assert_eq!(plan.calls[0].account, "alpha");
    let outcome = e.manager.confirm(&plan.id).await.unwrap();
    assert_eq!(outcome.state, PlanState::Failed);
    assert_eq!(outcome.results.len(), 1);
    assert!(
        outcome.results[0]
            .error
            .as_ref()
            .unwrap()
            .contains("git_error")
    );
    assert!(matches!(
        e.manager.confirm(&plan.id).await.unwrap_err(),
        Error::PlanNotPending {
            state: PlanState::Failed,
            ..
        }
    ));
}

#[tokio::test]
async fn secrets_never_reach_plans_logs_or_errors() {
    let e = env("[accounts.alpha]\nsession = true").await;
    e.secrets_set("alpha", "sess-alpha");
    expect_post(&e.server, "git/clone", 1).await;
    let plan = e
        .manager
        .plan(Request::GitClone {
            account: "alpha".into(),
            url: "https://github.com/o/r.git".into(),
            folder: "fresh".into(),
        })
        .await
        .unwrap();
    let outcome = e.manager.confirm(&plan.id).await.unwrap();
    let dump = format!(
        "{} {} {} {:?}",
        serde_json::to_string(&e.manager.plan_by_id(&plan.id).unwrap()).unwrap(),
        serde_json::to_string(&outcome).unwrap(),
        serde_json::to_string(&e.manager.history(50).unwrap()).unwrap(),
        e.manager.accounts(),
    );
    assert!(!dump.contains("key-alpha"));
    assert!(!dump.contains("sess-alpha"));
    let db = std::fs::read(e.manager.paths().db_file()).unwrap();
    let db = String::from_utf8_lossy(&db);
    assert!(!db.contains("key-alpha") && !db.contains("sess-alpha"));
}

trait SetSecret {
    fn secrets_set(&self, account: &str, secret: &str);
}

impl SetSecret for Env {
    fn secrets_set(&self, account: &str, secret: &str) {
        use manager_core::secrets::SecretStore;
        self.secrets.set(account, secret).unwrap();
    }
}
