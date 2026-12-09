//! The server against a manager on the mock site of `manager-core`'s tests (accounts
//! `alpha` and `beta`, leek 11 "Sprout"): security checks, then API round trips. Nothing
//! here talks to leekwars.com, and every write goes to the mock.

#[path = "../../manager-core/tests/common/mod.rs"]
mod common;

use std::sync::Arc;

use axum::Router;
use axum::body::Body;
use axum::http::{HeaderMap, Method, Request, StatusCode, header};
use common::*;
use http_body_util::BodyExt;
use manager_core::secrets::SecretStore;
use manager_protocol as proto;
use manager_server::{KEY_HEADER, ServeError, ServeOptions, Server};
use serde_json::{Value, json};
use tower::ServiceExt;
use wiremock::matchers::{body_string, method, path};
use wiremock::{Mock, ResponseTemplate};

struct App {
    e: Env,
    server: Server,
    router: Router,
    key: String,
    host: String,
}

fn options(web_dir: Option<std::path::PathBuf>) -> ServeOptions {
    ServeOptions {
        addr: "127.0.0.1:0".parse().unwrap(),
        web_dir,
    }
}

fn launch_token(server: &Server) -> String {
    let url = server.launch_url();
    url.split_once("#launch=").unwrap().1.to_owned()
}

/// A server over a manager on the mock site, with the launch token already exchanged.
async fn app(extra: &str, read_only: bool) -> App {
    let e = env(extra).await;
    let manager = Arc::new(e.reopen(extra, read_only));
    let server = Server::bind(manager, options(None)).await.unwrap();
    let host = format!("127.0.0.1:{}", server.local_addr().port());
    let router = server.router();
    let token = launch_token(&server);
    let mut app = App {
        e,
        server,
        router,
        key: String::new(),
        host,
    };
    let (status, _, body) = app
        .send(app.post(proto::routes::EXCHANGE, json!({ "token": token })))
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    app.key = body["key"].as_str().unwrap().to_owned();
    app
}

impl App {
    fn origin(&self) -> String {
        format!("http://{}", self.host)
    }

    /// A same-origin GET with the key, as the frontend sends it.
    fn get(&self, uri: &str) -> Request<Body> {
        Request::builder()
            .uri(uri)
            .header(header::HOST, &self.host)
            .header("sec-fetch-site", "same-origin")
            .header(KEY_HEADER, &self.key)
            .body(Body::empty())
            .unwrap()
    }

    /// A same-origin JSON POST with the key and the Origin, as the frontend sends it.
    fn post(&self, uri: &str, body: Value) -> Request<Body> {
        Request::builder()
            .method(Method::POST)
            .uri(uri)
            .header(header::HOST, &self.host)
            .header(header::ORIGIN, self.origin())
            .header("sec-fetch-site", "same-origin")
            .header(header::CONTENT_TYPE, "application/json")
            .header(KEY_HEADER, &self.key)
            .body(Body::from(body.to_string()))
            .unwrap()
    }

    async fn send(&self, request: Request<Body>) -> (StatusCode, HeaderMap, Value) {
        let response = self.router.clone().oneshot(request).await.unwrap();
        let status = response.status();
        let headers = response.headers().clone();
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        let body = serde_json::from_slice(&bytes)
            .unwrap_or_else(|_| Value::String(String::from_utf8_lossy(&bytes).into_owned()));
        (status, headers, body)
    }

    async fn ok<T: serde::de::DeserializeOwned>(&self, request: Request<Body>) -> T {
        let (status, _, body) = self.send(request).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        serde_json::from_value(body).unwrap()
    }
}

fn with(mut request: Request<Body>, name: &'static str, value: &str) -> Request<Body> {
    request.headers_mut().insert(name, value.parse().unwrap());
    request
}

fn without(mut request: Request<Body>, name: &'static str) -> Request<Body> {
    request.headers_mut().remove(name);
    request
}

// ---- security -------------------------------------------------------------------------

#[tokio::test]
async fn refuses_to_listen_beyond_127_0_0_1() {
    let e = env("").await;
    let manager = Arc::new(e.reopen("", true));
    for addr in ["0.0.0.0:0", "[::1]:0", "[::]:0", "127.0.0.2:0"] {
        let err = Server::bind(
            Arc::clone(&manager),
            ServeOptions {
                addr: addr.parse().unwrap(),
                web_dir: None,
            },
        )
        .await
        .unwrap_err();
        assert!(matches!(err, ServeError::NotLoopback(_)), "{addr}: {err}");
    }
    let server = Server::bind(manager, options(None)).await.unwrap();
    assert!(server.local_addr().ip().is_loopback());
    assert!(server.launch_url().starts_with("http://127.0.0.1:"));
}

#[tokio::test]
async fn wrong_host_is_refused() {
    let a = app("", false).await;
    for host in [
        "evil.example:80",
        "127.0.0.1:1",
        "localhost",
        "attacker.test",
    ] {
        let (status, _, body) = a
            .send(with(a.get(proto::routes::STATUS), "host", host))
            .await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{host}");
        assert_eq!(body["kind"], "forbidden");
        // The static frontend too (DNS rebinding).
        let page = Request::builder()
            .uri("/")
            .header(header::HOST, host)
            .body(Body::empty())
            .unwrap();
        assert_eq!(a.send(page).await.0, StatusCode::FORBIDDEN, "{host}");
    }
    let (status, ..) = a.send(without(a.get(proto::routes::STATUS), "host")).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    // localhost:<port> is the same server.
    let port = a.server.local_addr().port();
    let (status, ..) = a
        .send(with(
            a.get(proto::routes::STATUS),
            "host",
            &format!("localhost:{port}"),
        ))
        .await;
    assert_eq!(status, StatusCode::OK);
}

#[tokio::test]
async fn cross_origin_and_cross_site_calls_are_refused() {
    let a = app("", false).await;
    let port = a.server.local_addr().port();
    let other_port = format!("http://127.0.0.1:{}", port.wrapping_add(1));
    for origin in ["https://evil.example", "null", other_port.as_str()] {
        let (status, ..) = a
            .send(with(a.get(proto::routes::STATUS), "origin", origin))
            .await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{origin}");
        let (status, ..) = a
            .send(with(
                a.post(proto::routes::PLANS, json!({})),
                "origin",
                origin,
            ))
            .await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{origin}");
    }
    for site in ["same-site", "cross-site"] {
        let (status, ..) = a
            .send(with(a.get(proto::routes::STATUS), "sec-fetch-site", site))
            .await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{site}");
    }
    // A navigation from elsewhere may load the page (it holds no secret).
    let page = Request::builder()
        .uri("/")
        .header(header::HOST, &a.host)
        .header("sec-fetch-site", "cross-site")
        .body(Body::empty())
        .unwrap();
    assert_eq!(a.send(page).await.0, StatusCode::OK);
    // No CORS: a preflight gets no Access-Control-Allow-Origin.
    let preflight = Request::builder()
        .method(Method::OPTIONS)
        .uri(proto::routes::PLANS)
        .header(header::HOST, &a.host)
        .header(header::ORIGIN, "https://evil.example")
        .header("access-control-request-method", "POST")
        .header("access-control-request-headers", KEY_HEADER)
        .body(Body::empty())
        .unwrap();
    let (status, headers, _) = a.send(preflight).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert!(headers.get("access-control-allow-origin").is_none());
}

#[tokio::test]
async fn the_api_key_is_required() {
    let a = app("", false).await;
    let (status, _, body) = a
        .send(without(a.get(proto::routes::STATUS), KEY_HEADER))
        .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert_eq!(body["kind"], "unauthorized");
    let wrong = "0".repeat(a.key.len());
    for key in [wrong.as_str(), "short", ""] {
        let (status, ..) = a
            .send(with(a.get(proto::routes::DASHBOARD), KEY_HEADER, key))
            .await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{key}");
    }
    // Writes too, and nothing reaches the site.
    expect_post(&a.e.server, "leek/set-ai", 0).await;
    let request = json!({"action": "ai.assign", "account": "alpha", "leek": LEEK, "ai_path": "verdant/main.ls"});
    let (status, ..) = a
        .send(without(a.post(proto::routes::PLANS, request), KEY_HEADER))
        .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert!(
        a.ok::<Vec<proto::Plan>>(a.get(&proto::routes::plans(true)))
            .await
            .is_empty()
    );
}

#[tokio::test]
async fn csrf_rules_for_state_changing_calls() {
    let a = app("", false).await;
    let request = json!({"action": "ai.assign", "account": "alpha", "leek": LEEK, "ai_path": "verdant/main.ls"});
    // No Origin: refused even with the key.
    let (status, ..) = a
        .send(without(
            a.post(proto::routes::PLANS, request.clone()),
            "origin",
        ))
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    // A form-like body (what a cross-site form could send) is not JSON.
    let form = with(
        a.post(proto::routes::PLANS, request.clone()),
        "content-type",
        "application/x-www-form-urlencoded",
    );
    assert_eq!(a.send(form).await.0, StatusCode::UNSUPPORTED_MEDIA_TYPE);
    // Outside /api only GET.
    let post_page = Request::builder()
        .method(Method::POST)
        .uri("/")
        .header(header::HOST, &a.host)
        .body(Body::empty())
        .unwrap();
    assert_eq!(a.send(post_page).await.0, StatusCode::METHOD_NOT_ALLOWED);
}

#[tokio::test]
async fn the_launch_token_works_once() {
    let e = env("").await;
    let server = Server::bind(Arc::new(e.reopen("", false)), options(None))
        .await
        .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let file = server.write_launch_file(dir.path()).unwrap();
    assert!(file.exists());
    let token = launch_token(&server);
    let host = format!("127.0.0.1:{}", server.local_addr().port());
    let exchange = |token: &str| {
        Request::builder()
            .method(Method::POST)
            .uri(proto::routes::EXCHANGE)
            .header(header::HOST, &host)
            .header(header::ORIGIN, format!("http://{host}"))
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(json!({ "token": token }).to_string()))
            .unwrap()
    };
    let router = server.router();
    let wrong = router.clone().oneshot(exchange("nope")).await.unwrap();
    assert_eq!(wrong.status(), StatusCode::UNAUTHORIZED);
    assert!(file.exists(), "a wrong token does not use the link up");
    let first = router.clone().oneshot(exchange(&token)).await.unwrap();
    assert_eq!(first.status(), StatusCode::OK);
    assert!(!file.exists(), "the launch file goes once used");
    let second = router.clone().oneshot(exchange(&token)).await.unwrap();
    assert_eq!(second.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn security_headers_and_static_files() {
    let a = app("", false).await;
    let (_, headers, _) = a.send(a.get(proto::routes::STATUS)).await;
    let csp = headers["content-security-policy"].to_str().unwrap();
    assert!(csp.contains("frame-ancestors 'none'") && !csp.contains("unsafe-inline"));
    assert_eq!(headers["x-content-type-options"], "nosniff");
    assert_eq!(headers["x-frame-options"], "DENY");
    assert_eq!(headers["cache-control"], "no-store");
    // Not built: a page saying how to build it.
    let page = Request::builder()
        .uri("/plans")
        .header(header::HOST, &a.host)
        .body(Body::empty())
        .unwrap();
    let (status, _, body) = a.send(page).await;
    assert_eq!(status, StatusCode::OK);
    assert!(body.as_str().unwrap().contains("just web"));
    // Unknown API routes are JSON 404s.
    let (status, _, body) = a.send(a.get("/api/nope")).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(body["kind"], "not_found");

    // A built frontend: files, app routes, nothing outside.
    let dist = tempfile::tempdir().unwrap();
    std::fs::write(dist.path().join("index.html"), "<html>app</html>").unwrap();
    std::fs::write(dist.path().join("app.wasm"), b"\0asm").unwrap();
    let e = env("").await;
    let server = Server::bind(
        Arc::new(e.reopen("", true)),
        options(Some(dist.path().to_owned())),
    )
    .await
    .unwrap();
    assert!(server.serves_frontend());
    let host = format!("127.0.0.1:{}", server.local_addr().port());
    let get = |uri: &str| {
        Request::builder()
            .uri(uri)
            .header(header::HOST, &host)
            .body(Body::empty())
            .unwrap()
    };
    let router = server.router();
    let r = router.clone().oneshot(get("/app.wasm")).await.unwrap();
    assert_eq!(r.headers()["content-type"], "application/wasm");
    let r = router
        .clone()
        .oneshot(get("/leeks/alpha/11"))
        .await
        .unwrap();
    assert_eq!(r.headers()["content-type"], "text/html; charset=utf-8");
    let r = router.clone().oneshot(get("/../Cargo.toml")).await.unwrap();
    assert_ne!(r.status(), StatusCode::OK);
}

// ---- API round trips ------------------------------------------------------------------

const WORKSPACE: &str = "[workspace]\nai_folder = \"verdant\"";

#[tokio::test]
async fn status_dashboard_and_reads() {
    let a = app(WORKSPACE, false).await;
    let status: proto::ServerStatus = a.ok(a.get(proto::routes::STATUS)).await;
    assert!(!status.read_only);
    assert_eq!(status.now, T0);
    let names: Vec<_> = status.accounts.iter().map(|a| a.name.as_str()).collect();
    assert_eq!(names, ["alpha", "beta"]);
    assert_eq!(status.ai_folder.as_deref(), Some("verdant"));
    assert_eq!(status.max_break_percent, 2);

    let d: proto::Dashboard = a.ok(a.get(proto::routes::DASHBOARD)).await;
    assert_eq!(d.accounts.len(), 2);
    for acc in &d.accounts {
        assert!(acc.error.is_none(), "{:?}", acc.error);
        let summary = acc.summary.as_ref().unwrap();
        assert_eq!(summary.leeks[0].name, "Sprout");
        let health = acc.health.as_ref().unwrap();
        assert!(health.present && health.healthy(), "{health:?}");
        assert_eq!(health.files, 2);
    }
    assert_eq!(
        d.accounts[0].summary.as_ref().unwrap().farmer_name,
        "Farmer7"
    );

    let s: proto::AccountSummary = a.ok(a.get(&proto::routes::summary("beta"))).await;
    assert_eq!(s.habs, 10);
    let leek: proto::LeekDetail = a.ok(a.get(&proto::routes::leek("alpha", LEEK))).await;
    assert_eq!((leek.name.as_str(), leek.level), ("Sprout", LEVEL));
    let by_name: proto::LeekDetail = a.ok(a.get("/api/accounts/alpha/leeks/sprout")).await;
    assert_eq!(by_name.id, LEEK);
    let inv: proto::InventoryReport = a.ok(a.get(&proto::routes::inventory("alpha", false))).await;
    assert_eq!(inv.restat_potions + inv.admin_restat_potions, 3);
    let market: Vec<proto::MarketLine> = a
        .ok(a.get(&proto::routes::market("alpha", Some("potion"))))
        .await;
    assert_eq!(market[0].id, 49);
    assert_eq!(market[0].habs, Some(500_000));
    let fights: Vec<proto::FightLine> = a.ok(a.get(&proto::routes::fights("alpha", 10))).await;
    assert!(fights.is_empty());

    let (status, _, body) = a.send(a.get(&proto::routes::summary("nobody"))).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(body["kind"], "not_found");
    let (status, _, body) = a.send(a.get("/api/accounts/alpha/leeks/999")).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
}

#[tokio::test]
async fn saved_loadouts_and_recent_fights() {
    let a = app("", false).await;
    get(
        &a.e.server,
        "loadout/get-all",
        "key-alpha",
        json!({"loadouts": [{"id": 3, "name": "tank", "weapons": [37], "chips": [1],
            "components": [{"index": 0, "template": 290, "stats": null}],
            "stats": {"life": 100}}]}),
    )
    .await;
    let loadouts: Vec<proto::SavedLoadoutLine> =
        a.ok(a.get(&proto::routes::loadouts("alpha"))).await;
    assert_eq!(loadouts[0].name, "tank");
    assert_eq!(loadouts[0].capital["life"], 100);
    let build: Value = serde_json::from_str(&loadouts[0].build).unwrap();
    assert_eq!(build["type"], "leek-wars-loadout");
    assert_eq!(build["components"][0]["item"], 290);
}

#[tokio::test]
async fn plan_confirm_round_trip() {
    let a = app("", false).await;
    expect_post(&a.e.server, "leek/set-ai", 1).await;
    let request = proto::Request::AiAssign {
        account: "alpha".into(),
        leek: LEEK,
        ai_path: "verdant/main.ls".into(),
    };
    let submitted: proto::Submitted = a
        .ok(a.post(
            proto::routes::PLANS,
            serde_json::to_value(&request).unwrap(),
        ))
        .await;
    let plan = submitted.plan;
    assert!(submitted.outcome.is_none());
    assert!(plan.saved && plan.confirmable(T0));
    assert_eq!(plan.title, "Give leek Sprout the AI `verdant/main.ls`");
    assert_eq!(plan.calls[0].endpoint, "leek/set-ai");
    assert_eq!(plan.changes[0].before, "verdant/old.ls");
    assert_eq!(plan.expires_at, T0 + 15 * 60);
    assert_eq!(plan.input_hash.len(), 64);
    // The plan's JSON is the core's, field for field.
    let core = a.e.manager.plan_by_id(&plan.id).unwrap();
    assert_eq!(
        serde_json::to_value(&core).unwrap(),
        serde_json::to_value(&plan).unwrap()
    );

    let pending: Vec<proto::Plan> = a.ok(a.get(&proto::routes::plans(false))).await;
    assert_eq!(pending.len(), 1);
    let shown: proto::Plan = a.ok(a.get(&proto::routes::plan(&plan.id))).await;
    assert_eq!(shown, plan);

    let outcome: proto::Outcome = a
        .ok(a.post(&proto::routes::confirm(&plan.id), json!({})))
        .await;
    assert_eq!(outcome.state, proto::PlanState::Executed);
    let sent = received(&a.e.server, "leek/set-ai").await;
    assert_eq!(
        sent,
        [(
            "Bearer key-alpha".to_owned(),
            "leek_id=11&ai_path=verdant%2Fmain.ls".to_owned()
        )]
    );
    // At most once.
    let (status, _, body) = a
        .send(a.post(&proto::routes::confirm(&plan.id), json!({})))
        .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(body["kind"], "conflict");

    let log: Vec<proto::LogEntry> = a.ok(a.get(&proto::routes::history(10))).await;
    let events: Vec<_> = log.iter().map(|l| l.event.as_str()).collect();
    assert_eq!(events, ["executed", "planned"]);
    // Nothing in any answer looks like a key.
    for uri in [proto::routes::plans(true), proto::routes::history(10)] {
        let (_, _, body) = a.send(a.get(&uri)).await;
        assert!(!body.to_string().contains("key-alpha"));
    }
}

#[tokio::test]
async fn discard_refusals_and_expiry() {
    let a = app("", false).await;
    expect_post(&a.e.server, "leek/set-ai", 0).await;
    let request = json!({"action": "ai.assign", "account": "alpha", "leek": LEEK, "ai_path": "verdant/main.ls"});
    let s: proto::Submitted = a.ok(a.post(proto::routes::PLANS, request.clone())).await;
    let _: Value = a
        .ok(a.post(&proto::routes::discard(&s.plan.id), json!({})))
        .await;
    let (status, ..) = a
        .send(a.post(&proto::routes::confirm(&s.plan.id), json!({})))
        .await;
    assert_eq!(status, StatusCode::CONFLICT);
    // Expired.
    let s: proto::Submitted = a.ok(a.post(proto::routes::PLANS, request)).await;
    a.e.clock.advance(15 * 60 + 1);
    let (status, _, body) = a
        .send(a.post(&proto::routes::confirm(&s.plan.id), json!({})))
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    // Refused at planning: a file the account does not have.
    let bad = json!({"action": "ai.assign", "account": "alpha", "leek": LEEK, "ai_path": "verdant/nope.ls"});
    let (status, _, body) = a.send(a.post(proto::routes::PLANS, bad)).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(body["kind"], "refused");
    // Malformed requests.
    let (status, ..) = a
        .send(a.post(proto::routes::PLANS, json!({"action": "farm.delete"})))
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    let (status, ..) = a
        .send(a.post(&proto::routes::confirm("nope"), json!({})))
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn read_only_plans_are_dry_runs() {
    let a = app("[accounts.alpha]\nsession = true\nlogin = \"Alpha\"", true).await;
    expect_post(&a.e.server, "leek/set-ai", 0).await;
    expect_post(&a.e.server, "farmer/login-token", 0).await;
    let status: proto::ServerStatus = a.ok(a.get(proto::routes::STATUS)).await;
    assert!(status.read_only);
    let request = json!({"action": "ai.assign", "account": "alpha", "leek": LEEK, "ai_path": "verdant/main.ls"});
    let s: proto::Submitted = a.ok(a.post(proto::routes::PLANS, request)).await;
    assert!(!s.plan.saved && s.plan.id.starts_with("dry-"));
    assert!(!s.plan.confirmable(T0));
    let (status, _, body) = a
        .send(a.post(&proto::routes::confirm(&s.plan.id), json!({})))
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(body["kind"], "read_only");
    let login = json!({"password": "pw"});
    let (status, _, body) = a
        .send(a.post(&proto::routes::session_login("alpha"), login))
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(body["kind"], "read_only");
}

#[tokio::test]
async fn forge_preview_is_blocked_above_the_cap() {
    let a = app("", false).await;
    Mock::given(method("POST"))
        .and(path("/api/component/alteration-preview"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "rolls": {"life": {"points": 20}}, "probability": 0.25,
            "break_probability": 0.6, "fits": true
        })))
        .mount(&a.e.server)
        .await;
    expect_post(&a.e.server, "component/alter", 0).await;
    let catalog: proto::ForgeCatalog = a.ok(a.get(&proto::routes::forge("alpha"))).await;
    assert_eq!(catalog.components[0].inventory_id, 700);
    let body = serde_json::to_value(proto::ForgePreviewRequest {
        component: 700,
        alterations: vec![(1, 2)],
    })
    .unwrap();
    let preview: proto::ForgePreview = a
        .ok(a.post(&proto::routes::forge_preview("alpha"), body))
        .await;
    assert_eq!(preview.breaks, Some(0.6));
    assert!(preview.blocked.as_deref().unwrap().contains("cap of 2 %"));
    let request = json!({"action": "forge.alter", "account": "alpha", "component": 700, "alterations": [[1, 2]]});
    let (status, _, body) = a.send(a.post(proto::routes::PLANS, request)).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(body["message"].as_str().unwrap().contains("above the cap"));
}

#[tokio::test]
async fn session_login_keeps_the_token_out_of_answers() {
    let a = app("[accounts.alpha]\nsession = true\nlogin = \"Alpha\"", false).await;
    Mock::given(method("POST"))
        .and(path("/api/farmer/login-token"))
        .and(body_string("login=Alpha&password=pw"))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(json!({"error": "two_factor_required"})),
        )
        .mount(&a.e.server)
        .await;
    Mock::given(method("POST"))
        .and(path("/api/farmer/login-token"))
        .and(body_string("login=Alpha&password=pw&code=123456"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "farmer": {"id": 7, "name": "Farmer7"}, "token": "sess-new"
        })))
        .mount(&a.e.server)
        .await;
    get(
        &a.e.server,
        "farmer/get-from-token",
        "sess-new",
        farmer_json(7, 1),
    )
    .await;
    let uri = proto::routes::session_login("alpha");
    let (status, _, body) = a.send(a.post(&uri, json!({"password": "pw"}))).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(body["kind"], "two_factor_required");
    let (status, _, body) = a
        .send(a.post(&uri, json!({"password": "pw", "code": "123456"})))
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["stored"], true);
    assert!(!body.to_string().contains("sess-new"));
    assert_eq!(
        a.e.secrets.get("alpha").unwrap().as_deref(),
        Some("sess-new")
    );
    let status: proto::SessionStatus = a.ok(a.get(&proto::routes::session("alpha"))).await;
    assert_eq!(status.valid, Some(true));
    let (_, _, log) = a.send(a.get(&proto::routes::history(10))).await;
    assert!(!log.to_string().contains("sess-new") && !log.to_string().contains("\"pw\""));
    let (status, _, body) = a.send(a.post(&uri, json!({"password": ""}))).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
}

#[tokio::test]
async fn ai_status_uses_the_configured_tree_only() {
    let a = app(WORKSPACE, false).await;
    let (status, _, body) = a.send(a.get(&proto::routes::ai_status(None))).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(body["message"].as_str().unwrap().contains("ai_dir"));
    let tree = a.e.dir.path().join("tree");
    std::fs::create_dir_all(&tree).unwrap();
    std::fs::write(tree.join("main.ls"), "return 1;\n").unwrap();
    Mock::given(method("POST"))
        .and(path("/api/ai/read-many"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "files": [{"path": "verdant/main.ls", "code": "return 1;\n"}],
            "skipped": [], "remaining": []
        })))
        .mount(&a.e.server)
        .await;
    let extra = format!(
        "[workspace]\nai_folder = \"verdant\"\nai_dir = \"{}\"",
        tree.display()
    );
    let manager = Arc::new(a.e.reopen(&extra, false));
    let server = Server::bind(manager, options(None)).await.unwrap();
    let mut b = App {
        host: format!("127.0.0.1:{}", server.local_addr().port()),
        router: server.router(),
        key: String::new(),
        server,
        e: a.e,
    };
    let token = launch_token(&b.server);
    let (_, _, body) = b
        .send(b.post(proto::routes::EXCHANGE, json!({ "token": token })))
        .await;
    b.key = body["key"].as_str().unwrap().to_owned();
    let status: Vec<proto::AiStatus> = b.ok(b.get(&proto::routes::ai_status(None))).await;
    assert_eq!(status.len(), 2);
    assert_eq!(status[0].same, 1);
    assert_eq!(status[0].only_remote, ["old.ls"]);
}

#[tokio::test]
async fn harvest_counts_only_when_read_only() {
    let corpus = tempfile::tempdir().unwrap();
    let extra = format!("[workspace]\nfights_dir = \"{}\"", corpus.path().display());
    let a = app(&extra, true).await;
    Mock::given(path("/api/history/get-farmer-history/7"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"fights": [
            {"id": 100, "status": 2}, {"id": 101, "status": 1}
        ]})))
        .mount(&a.e.server)
        .await;
    Mock::given(path("/api/history/get-farmer-history/8"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"fights": []})))
        .mount(&a.e.server)
        .await;
    Mock::given(path(format!("/api/history/get-leek-history/{LEEK}")))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"fights": [
            {"id": 102, "status": 2}
        ]})))
        .mount(&a.e.server)
        .await;
    Mock::given(path("/api/fight/get/100"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"id": 100})))
        .expect(0)
        .mount(&a.e.server)
        .await;
    let body = serde_json::to_value(proto::HarvestRequest {
        accounts: vec![],
        limit: 10,
    })
    .unwrap();
    let report: proto::HarvestReport = a.ok(a.post(proto::routes::HARVEST, body)).await;
    assert_eq!(report.accounts.len(), 2);
    assert_eq!(report.accounts[0].seen, 2);
    assert_eq!((report.missing, report.added, report.left), (2, 0, 2));
}

#[tokio::test]
async fn fight_reproduction_plans_and_results() {
    let a = app("[accounts.alpha]\nsession = true", false).await;
    a.e.secrets.set("alpha", "sess-alpha").unwrap();
    for (id, record) in [
        (5000, fight_record(5000, 8, "Sprout")),
        (9000, fight_record(9000, 8, "Sprout")),
    ] {
        Mock::given(method("GET"))
            .and(path(format!("/api/fight/get/{id}")))
            .respond_with(ResponseTemplate::new(200).set_body_json(record))
            .mount(&a.e.server)
            .await;
    }
    for (endpoint, answer) in [
        ("test-leek/new", json!({"id": 31})),
        ("test-leek/update", json!({})),
        ("test-scenario/new", json!({"id": 52})),
        ("test-scenario/update", json!({})),
        ("test-scenario/add-leek", json!({})),
        ("ai/test-scenario", json!({"fight": 9000})),
    ] {
        Mock::given(method("POST"))
            .and(path(format!("/api/{endpoint}")))
            .respond_with(ResponseTemplate::new(200).set_body_json(answer))
            .mount(&a.e.server)
            .await;
    }
    let request = proto::Request::FightReproduce {
        account: "alpha".into(),
        source: proto::FightSource::Fight(5000),
        ai: None,
        fallback_ai: None,
        explicit_map: false,
    };
    let submitted: proto::Submitted = a
        .ok(a.post(
            proto::routes::PLANS,
            serde_json::to_value(&request).unwrap(),
        ))
        .await;
    let plan = submitted.plan;
    assert_eq!(plan.action, "fight.reproduce");
    assert_eq!(plan.calls.len(), 9);
    let core = a.e.manager.plan_by_id(&plan.id).unwrap();
    assert_eq!(
        serde_json::to_value(&core).unwrap(),
        serde_json::to_value(&plan).unwrap()
    );
    // Before it runs there is no result.
    let (status, _, _) = a
        .send(a.get(&proto::routes::reproduction(&plan.id, 0)))
        .await;
    assert_ne!(status, StatusCode::OK);
    let outcome: proto::Outcome = a
        .ok(a.post(&proto::routes::confirm(&plan.id), json!({})))
        .await;
    assert_eq!(outcome.state, proto::PlanState::Executed);
    let result: proto::ReproductionResult =
        a.ok(a.get(&proto::routes::reproduction(&plan.id, 0))).await;
    assert_eq!(result.fight_id, 9000);
    assert_eq!(result.url, "https://leekwars.com/fight/9000");
    assert!(result.comparison.unwrap().identical);
}
