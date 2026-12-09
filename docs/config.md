# Configuration

`~/.config/leekwars-manager/config.toml` (or `$LW_MANAGER_HOME/config.toml`; data in
`~/.local/share/leekwars-manager/` or `$LW_MANAGER_HOME/data/`). Unknown keys are errors.

```toml
read_only = false                       # true: every write disabled
env_file = "/path/to/leekwars/.env"     # LEEKWARS_TOKEN_<NAME> variables (read only)

[api]
key_scope = "account"                   # tier the API keys were created with
# base_url = "https://leekwars.com/api/"
# min_interval_ms = 200                 # 5 requests per second, across all accounts

[workspace]
fights_dir = "/path/to/leekwars/leekwars-private/data/fights"
ai_dir = "/path/to/leekwars-verdant"    # local working tree of the deployed AI
ai_folder = "verdant"                   # its folder (git clone) on the accounts

[forge]
max_break_percent = 2                   # alterations above this break probability are refused

[accounts.main]
session = true                          # opt in to session-only actions
login = "MyLogin"                       # login name for `lw session login` (not a secret)
# key_scope = "player"                  # this account's key tier, if different
# token_var = "OTHER_VAR"               # if the key is not in LEEKWARS_TOKEN_MAIN

[[preapproved]]
name = "deploy verdant"
action = "ai.pull"
accounts = ["*"]
max_per_day = 10

[[preapproved]]
name = "daily garden"
action = "garden.fight"
accounts = ["*"]
max_fights = 100                        # garden fights per account and 24 hours (default 0)

[daily]
timezone = "Europe/Paris"               # the day a routine runs once in

[[routine]]
name = "daily"
steps = [
    { action = "garden.fight", behavior = "balanced", keep = 2, team = true },
    { action = "tournament.register" },
    { action = "fights.harvest" },
]
```

Routines, their step options and pre-approval examples: [Daily automation](daily.md).

Accounts are every `[accounts.<name>]` table plus every `LEEKWARS_TOKEN_<NAME>` variable of
the process environment or the `env_file` (only `LEEKWARS_TOKEN*` entries are read from it).
