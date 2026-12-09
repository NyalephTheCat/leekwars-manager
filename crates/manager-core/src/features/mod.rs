//! The features: reads (accounts, leeks, inventory, AI status, fights) and the computation of
//! each write's plan.

pub mod ai;
pub mod boss;
pub mod fights;
pub mod forge;
pub mod garden;
pub mod git;
pub mod inventory;
pub mod leeks;
pub mod loadout;
pub mod loot;
pub mod market;
#[cfg(feature = "lab")]
pub mod optimize;
pub mod reopt;
pub mod session;
pub mod share;
pub mod tournament;

use crate::error::Result;
use crate::manager::Manager;
use crate::plan::{Draft, Request};

/// Computes the draft of a request from the accounts' current state.
pub(crate) async fn draft(m: &Manager, request: &Request) -> Result<Draft> {
    match request {
        Request::AiPull {
            accounts,
            folder,
            rebase,
        } => ai::pull_draft(m, accounts, folder, *rebase).await,
        Request::AiAssign {
            account,
            leek,
            ai_path,
        } => ai::assign_draft(m, account, *leek, ai_path).await,
        Request::LoadoutApply {
            account,
            leek,
            build,
            build_name,
            ..
        } => loadout::apply_draft(m, account, *leek, build, build_name).await,
        Request::Restat { account, leek } => loadout::restat_draft(m, account, *leek).await,
        Request::MarketBuy {
            account,
            item,
            quantity,
            currency,
        } => market::buy_draft(m, account, *item, *quantity, *currency).await,
        Request::ForgeAlter {
            account,
            component,
            alterations,
        } => forge::alter_draft(m, account, *component, alterations).await,
        Request::GitClone {
            account,
            url,
            folder,
        } => git::clone_draft(m, account, url, folder).await,
        Request::GitCheckout {
            account,
            folder,
            branch,
        } => git::checkout_draft(m, account, folder, branch).await,
        Request::FightReproduce {
            account,
            source,
            ai,
            fallback_ai,
            explicit_map,
        } => {
            let options = share::ReproduceOptions {
                ai: ai.clone(),
                fallback_ai: fallback_ai.clone(),
                explicit_map: *explicit_map,
            };
            share::reproduce_draft(m, account, source, &options).await
        }
        Request::GardenFight {
            account,
            target,
            count,
            policy,
            ..
        } => garden::fight_draft(m, account, target, *count, *policy).await,
        Request::GardenBoss {
            account,
            boss,
            participants,
            count,
            min_win,
            ..
        } => {
            boss::boss_draft(
                m,
                account,
                *boss,
                participants,
                *count,
                f64::from(*min_win) / 1000.0,
            )
            .await
        }
        Request::GardenBuyFights { account } => garden::buy_fights_draft(m, account).await,
        Request::LeekCapital {
            account,
            leek,
            stat,
            ..
        } => loadout::capital_draft(m, account, *leek, stat).await,
        Request::TournamentRegister { account, entrants } => {
            tournament::tournament_draft(m, account, entrants, true).await
        }
        Request::TournamentUnregister { account, entrants } => {
            tournament::tournament_draft(m, account, entrants, false).await
        }
        Request::BrRegister { account, leeks } => {
            tournament::br_draft(m, account, leeks, true).await
        }
        Request::BrUnregister { account, leeks } => {
            tournament::br_draft(m, account, leeks, false).await
        }
    }
}

/// A folder path as the site writes it: no leading or trailing slash.
pub(crate) fn folder_path(folder: &str) -> String {
    folder.trim_matches('/').to_owned()
}
