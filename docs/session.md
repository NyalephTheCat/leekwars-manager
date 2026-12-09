# Sessions and security

API keys cover the `base`, `player` and (with an `account` key) `account` endpoints. About 230
of the site's endpoints are `session`-only — among those the manager uses: `git/clone`,
`git/checkout`, `git/status`, `git/branches`, `market/buy-crystals-quantity`. The manager
reaches them through a logged-in session (D-039).

## Login flow (facts from the official client and the service list)

- `POST farmer/login-token` with `login`, `password` (and `code` for two-factor accounts)
  returns the farmer and a **session token** (a JWT) in `token`. The website itself uses
  `farmer/login`, which sets an httpOnly cookie instead and sends `Authorization: Bearer $`;
  the token variant suits a non-browser client.
- Two-factor accounts first get the error `two_factor_required`; the same request is sent
  again with `code`.
- The session token is then sent like an API key: `Authorization: Bearer <token>`.
- `farmer/get-from-token` checks it; `POST farmer/disconnect` ends it. No refresh endpoint or
  lifetime is published: an expired session shows as rejected in `lw session status` and is
  renewed by logging in again.

## Storage

- **Opt-in per account**: `session = true` under `[accounts.<name>]`; without it the manager
  never logs the account in nor reads a stored session.
- **Password**: asked by `lw session login` without echo, held in a zeroized buffer, sent once
  to `farmer/login-token`, dropped. Never stored, logged or written.
- **Session token**: in the OS keyring (`keyring` crate: Secret Service on Linux, Keychain on
  macOS, Credential Manager on Windows), service `leekwars-manager`, user `session:<account>`.
  Never in a file, the database, a plan, the log or a front-end.
- **Same farmer**: a session is stored only if it belongs to the farmer of the account's API
  key; otherwise it is closed and refused.
- **Per call**: a plan's call uses the session only when the endpoint is `session`-only or
  the key's tier is too low; each call shows which credential it uses.

## What the owner does to enable it

1. Add `session = true` and `login = "<login name>"` under `[accounts.<name>]` for each
   account that needs session-only actions.
2. Run `lw session login --account <name>` (password and, if enabled, the two-factor code).
3. Check with `lw session status --account <name>`; end with `lw session logout`.

The keyring must be unlocked (a Secret Service provider such as GNOME Keyring or KWallet on
Linux). In tests a memory store replaces it.

## Other rules

- API keys come from the environment or the configured `.env` file and stay in the core:
  `Token` is redacted in `Debug`/`Display` and never part of an error.
- Clone URLs must be `https://` without credentials: plans and the log keep URLs.
- Requests are spaced 200 ms apart across all accounts and sessions (one shared limiter), and
  `429 rate_limit` answers are retried after their `retry_after`.
- The local web server (`lw serve`) listens on 127.0.0.1 only, checks `Host`/`Origin` and
  needs a per-process key on every call; it receives plans and reports, never credentials.
  A login from the web page posts the password to that local server only (see
  [Web app](web.md)).
