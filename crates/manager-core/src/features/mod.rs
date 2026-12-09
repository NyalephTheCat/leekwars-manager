//! The features: reads (accounts, leeks, inventory, AI status, fights) and the computation of
//! each write's plan.

pub mod ai;
pub mod fights;
pub mod forge;
pub mod git;
pub mod inventory;
pub mod leeks;
pub mod loadout;
pub mod market;
pub mod session;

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
    }
}

/// A folder path as the site writes it: no leading or trailing slash.
pub(crate) fn folder_path(folder: &str) -> String {
    folder.trim_matches('/').to_owned()
}
