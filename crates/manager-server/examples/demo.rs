//! The web app over a mock of the site with two made-up accounts (`alpha`, `beta`): no real
//! account, no network. Plans can be confirmed: the mock answers every write with `{}`.
//!
//! ```sh
//! just web && cargo run -p manager-server --example demo     # or: just demo
//! DEMO_PORT=7400 cargo run -p manager-server --example demo
//! ```

#[path = "../../manager-core/tests/common/mod.rs"]
mod common;

use std::net::{Ipv4Addr, SocketAddr};
use std::sync::Arc;

use manager_server::{ServeOptions, Server, default_web_dir};
use serde_json::json;
use wiremock::matchers::{method, path, path_regex};
use wiremock::{Mock, ResponseTemplate};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let work = tempfile::tempdir()?;
    let tree = work.path().join("ai");
    std::fs::create_dir_all(&tree)?;
    std::fs::write(tree.join("main.ls"), "return 1;\n")?;
    std::fs::write(tree.join("new.ls"), "return 2;\n")?;
    let fights = work.path().join("fights");
    std::fs::create_dir_all(&fights)?;
    let config = format!(
        "[workspace]\nai_folder = \"verdant\"\nai_dir = \"{}\"\nfights_dir = \"{}\"\n\
         [accounts.alpha]\nsession = true\nlogin = \"Alpha\"\n\
         [[preapproved]]\nname = \"demo fights\"\naction = \"garden.fight\"\n\
         accounts = [\"*\"]\nmax_fights = 20\n\
         [[routine]]\nname = \"daily\"\ndescription = \"garden, tournaments, harvest\"\n\
         steps = [{{ action = \"garden.fight\", fights = 3 }}, \
         {{ action = \"tournament.register\" }}, {{ action = \"fights.harvest\" }}]",
        tree.display(),
        fights.display()
    );
    let e = common::env(&config).await;
    let site = &e.server;
    Mock::given(method("POST"))
        .and(path("/api/component/alteration-preview"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "rolls": {"life": {"points": 20}}, "probability": 0.7,
            "break_probability": 0.01, "fits": true
        })))
        .mount(site)
        .await;
    Mock::given(method("POST"))
        .and(path("/api/ai/read-many"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "files": [{"path": "verdant/main.ls", "code": "return 1;\n"}],
            "skipped": [], "remaining": []
        })))
        .mount(site)
        .await;
    Mock::given(path_regex("^/api/loadout/get-all$"))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(json!({"loadouts": [
                {"id": 3, "name": "tank", "weapons": [37], "chips": [1],
                 "components": [], "stats": {"life": 100}}
            ]})),
        )
        .mount(site)
        .await;
    Mock::given(path_regex("^/api/history/get-(farmer|leek)-history/"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"fights": [
            {"id": 100, "status": 2, "date": 1_800_000_000, "type": 0, "context": 2,
             "result": "win", "leeks1": [{"name": "Sprout"}], "leeks2": [{"name": "Rival"}]}
        ]})))
        .mount(site)
        .await;
    Mock::given(path_regex("^/api/fight/get/"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"id": 100, "data": {}})))
        .mount(site)
        .await;
    Mock::given(path("/api/garden/get"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"garden": {
            "fights": 42, "max_fights": 100, "farmer_enabled": true, "team_enabled": true,
            "my_compositions": [{"id": 31, "name": "Squad", "team_name": "Team", "fights": 4,
                                 "talent": 900, "level": 10}],
            "team_fights": 4, "max_team_fights": 10, "battle_royale_fights": 10,
            "max_battle_royale_fights": 10, "battle_royale_enabled": true,
            "tournaments": {"farmer": false, "leeks": [], "compositions": [31]}
        }})))
        .mount(site)
        .await;
    Mock::given(path_regex(
        "^/api/garden/get-(leek|farmer|composition)-opponents",
    ))
    .respond_with(
        ResponseTemplate::new(200).set_body_json(json!({"opponents": [
            {"id": 201, "name": "Rival", "level": 50, "talent": 300},
            {"id": 202, "name": "Weakling", "level": 49, "talent": 120}
        ]})),
    )
    .mount(site)
    .await;
    // Every other write succeeds (last resort).
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"set": {"id": 1}})))
        .with_priority(u8::MAX)
        .mount(site)
        .await;

    let port = std::env::var("DEMO_PORT")
        .ok()
        .and_then(|p| p.parse().ok())
        .unwrap_or(0);
    let server = Server::bind(
        Arc::new(e.reopen(&config, false)),
        ServeOptions {
            addr: SocketAddr::from((Ipv4Addr::LOCALHOST, port)),
            web_dir: default_web_dir(),
        },
    )
    .await?;
    if !server.serves_frontend() {
        eprintln!("the frontend is not built: run `just web` first");
    }
    println!(
        "demo (mock site, made-up accounts) on {}",
        server.base_url()
    );
    println!("one-time launch link: {}", server.launch_url());
    server
        .run(async {
            let _ = tokio::signal::ctrl_c().await;
        })
        .await?;
    Ok(())
}
