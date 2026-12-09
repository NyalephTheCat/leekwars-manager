//! Sessions: logging an account in (opt-in per account) for the endpoints no API key
//! reaches. The session token goes to the OS keyring; the password is used once and dropped.

use leekwars_api::ApiError;
use manager_store::LogEntry;
use serde::{Deserialize, Serialize};
use serde_json::json;
use zeroize::Zeroizing;

use crate::error::{Error, Result};
use crate::manager::Manager;

/// The session state of an account.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionStatus {
    /// Account.
    pub account: String,
    /// Opted in (`session = true`).
    pub opted_in: bool,
    /// A session token is stored.
    pub stored: bool,
    /// The site accepts it (checked when stored).
    pub valid: Option<bool>,
    /// Farmer name of the session.
    pub farmer: Option<String>,
}

impl Manager {
    fn session_log(&self, account: &str, event: &str) -> Result<()> {
        self.store().append_log(&LogEntry {
            seq: 0,
            at: self.now(),
            plan_id: None,
            action: "session".into(),
            accounts: vec![account.to_owned()],
            event: event.into(),
            detail: json!({}),
            habs: 0,
            crystals: 0,
        })?;
        Ok(())
    }

    async fn store_secret(&self, account: &str, secret: Option<String>) -> Result<()> {
        let secrets = self.secrets();
        let account = account.to_owned();
        tokio::task::spawn_blocking(move || match secret {
            Some(s) => {
                let s = Zeroizing::new(s);
                secrets.set(&account, &s)
            }
            None => secrets.delete(&account),
        })
        .await
        .map_err(|e| Error::Secrets(e.to_string()))?
        .map_err(Error::Secrets)
    }

    /// Logs an account in (`farmer/login-token`) and keeps the session token in the
    /// credential store. Needs `session = true` for the account; `login` defaults to its
    /// configured login. The session must belong to the same farmer as the account's API key.
    /// Fails with [`Error::TwoFactorRequired`] until `code` is given for accounts with 2FA.
    pub async fn session_login(
        &self,
        account: &str,
        login: Option<&str>,
        password: Zeroizing<String>,
        code: Option<&str>,
    ) -> Result<SessionStatus> {
        self.ensure_writable("logging in")?;
        let acc = self.account(account)?.clone();
        if !acc.session_opt_in {
            return Err(Error::Config(format!(
                "account `{}` has not opted in to sessions: set `session = true` under [accounts.{}]",
                acc.name, acc.name
            )));
        }
        let login = login
            .map(str::to_owned)
            .or(acc.login.clone())
            .ok_or_else(|| {
                Error::Config(format!(
                    "no login for `{}`: pass --login or set `login` under [accounts.{}]",
                    acc.name, acc.name
                ))
            })?;
        let logged = match self.base_client().login(&login, &password, code).await {
            Ok(l) => l,
            Err(ApiError::Api { error, .. }) if error == "two_factor_required" => {
                return Err(Error::TwoFactorRequired);
            }
            Err(e) => return Err(e.into()),
        };
        drop(password);
        let session = self
            .base_client()
            .with_token(Some(logged.token.clone()), None);
        let farmer_id = logged.farmer.get("id").and_then(serde_json::Value::as_u64);
        if acc.key.is_some() {
            let key_farmer = self.key_client(&acc.name)?.farmer().await?.id;
            if farmer_id != Some(key_farmer) {
                // Best effort: do not leave an unused session open.
                let _ = session.disconnect().await;
                return Err(Error::Refused(format!(
                    "the session is for farmer {farmer_id:?}, the API key of `{}` for {key_farmer}: not stored",
                    acc.name
                )));
            }
        }
        self.store_secret(&acc.name, Some(logged.token.secret().to_owned()))
            .await?;
        self.session_log(&acc.name, "login")?;
        Ok(SessionStatus {
            account: acc.name,
            opted_in: true,
            stored: true,
            valid: Some(true),
            farmer: logged
                .farmer
                .get("name")
                .and_then(serde_json::Value::as_str)
                .map(str::to_owned),
        })
    }

    /// Whether an account has a session, and whether the site still accepts it.
    pub async fn session_status(&self, account: &str) -> Result<SessionStatus> {
        let acc = self.account(account)?.clone();
        let token = self.session_token(&acc.name).await?;
        let mut status = SessionStatus {
            account: acc.name.clone(),
            opted_in: acc.session_opt_in,
            stored: token.is_some(),
            valid: None,
            farmer: None,
        };
        if let Some(token) = token {
            let client = self.base_client().with_token(Some(token), None);
            match client.farmer().await {
                Ok(f) => {
                    status.valid = Some(true);
                    status.farmer = Some(f.name);
                }
                Err(ApiError::Api { status: 401, .. }) => status.valid = Some(false),
                Err(e) => return Err(e.into()),
            }
        }
        Ok(status)
    }

    /// Ends an account's session on the site (best effort) and forgets its token.
    pub async fn session_logout(&self, account: &str) -> Result<SessionStatus> {
        self.ensure_writable("logging out")?;
        let acc = self.account(account)?.clone();
        if let Some(token) = self.session_token(&acc.name).await? {
            let _ = self
                .base_client()
                .with_token(Some(token), None)
                .disconnect()
                .await;
        }
        self.store_secret(&acc.name, None).await?;
        self.session_log(&acc.name, "logout")?;
        Ok(SessionStatus {
            account: acc.name,
            opted_in: acc.session_opt_in,
            stored: false,
            valid: None,
            farmer: None,
        })
    }
}
