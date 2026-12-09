# Account write safety

Implements the project's [account write safety](https://nyalephthecat.github.io/leekwars-dev/design/account-safety.html)
design (D-017) in `manager-core`, so every front-end behaves the same.

## Plan

A front-end turns an action into a `Request` (`ai.pull`, `ai.assign`, `loadout.apply`,
`leek.restat`, `market.buy`, `forge.alter`, `git.clone`, `git.checkout`, `fight.reproduce`, and the
daily ones: `garden.fight`, `garden.buy_fights`, `leek.capital`, `tournament.*`, `br.*`) and calls
`Manager::plan` (or `Manager::submit`). Planning **reads** the accounts and produces a `Plan`:

- `calls`: the exact API calls, in order: account, credential (key or session), scope the
  endpoint needs, method, endpoint and every form parameter. A parameter can refer to an
  earlier call's answer (`loadout/apply` takes the `set_id` that `loadout/create` returns),
  also inside a JSON parameter (the test map id in a test scenario's data);
- `changes`: what changes, before → after (capital per characteristic, weapons and chips
  added or removed, component slots, habs, potions, the leek's AI, a folder's branch…);
- `warnings`, `cost` (habs, crystals, restat potions);
- `title` (one line) and `risks` (what it spends, forge odds, session use; derived from the
  plan, not part of its hash);
- `inputs`: the account state the plan was computed from (only the fields that matter, so
  unrelated activity such as new fights does not invalidate it);
- `input_hash`: SHA-256 of the canonical JSON (keys sorted) of the request, the inputs and
  the calls.

Plans that break the game rules or the account's means are **refused at planning** (a build
over the weapon slots, items the account does not own, not enough habs, no restat potion, an
alteration that does not fit or whose break probability is above
`[forge] max_break_percent`…). The plan is stored as `pending` and expires 15 minutes later.

## Confirm

`Manager::confirm(id)`:

1. refuses in read-only mode, for unknown plans and for plans that are not `pending`
   (executed, failed, stale, expired, discarded): **a plan runs at most once**;
2. refuses expired plans (and marks them `expired`);
3. **recomputes** the plan from its stored request (a build's text is stored, not its path)
   and compares the hash: if the account changed, the plan becomes `stale` and nothing is
   sent;
4. claims the plan atomically (`UPDATE … WHERE state = 'pending'`): two confirmations
   racing cannot both run it;
5. sends the calls in order and stops at the first failure: the plan ends `executed` or
   `failed` (never retried: plan again). In a plan of garden fights, a fight the site refuses
   for its opponent (`target_not_in_garden`…, after choosing again a few times) or because it
   is still generating the previous one is reported and the next fight still runs; any other
   error (no fight left, a credential…) stops the rest;
6. logs the outcome (answers with anything looking like a credential redacted).

Everything is in the local log (`lw history`): planned, executed, failed, stale, expired,
discarded, session login and logout.

## Read-only

`--read-only` (or `read_only = true`) disables every write, local or remote: plans are dry runs
(`dry-…` ids, not stored, cannot be confirmed), the database is opened read-only (or kept in
memory), the API cache is not written, fight harvests only count, sessions cannot be opened or
closed.

## Pre-approvals

A `[[preapproved]]` entry lets `Manager::submit` confirm a plan at once when **all** of these
hold: same action type; every account in its `accounts` (`"*"` for all); every leek in its
`leeks` (if given); the plan's habs, crystals and potions within `max_habs`, `max_crystals`,
`max_potions` (**default 0**: a pre-approval never spends unless it says how much); the plan's
garden fights, plus those the account started in the last 24 hours, within `max_fights`
(default 0 as well); fewer executions of the action in the last 24 hours than `max_per_day`. The plan is still computed,
stored, hash-checked and logged; the outcome names the pre-approval. Anything else waits for
`lw plan confirm`.

## Credentials per call

The site's service list gives each endpoint a scope: `base` < `player` < `account`, or
`session`. An API key reaches the scopes up to the tier it was created with (`key_scope` in
the config, per account or globally); `session` endpoints need a logged-in session. Each call
of a plan uses the key when its tier allows, else the account's session; otherwise planning
fails saying what is missing ("needs an `account` key"). The scopes of the endpoints the
manager calls are in `manager_core::scope::ENDPOINT_SCOPES`; the live smoke test checks them
against the site.
