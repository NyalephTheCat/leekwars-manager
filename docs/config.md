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

[optimize]                              # per-leek re-optimisation (lw loadout optimize, loadout.optimize)
screening_pairs = 24                    # observations per candidate and fight type
validation_pairs = 200                  # at most, on fresh seeds; 0: screening only (never "validated")
allow_purchases = false                 # tiers the routine may propose: spend is always on
# habs_cap = 200000                     # habs a purchase proposal may cost
allow_restat = false
allow_forge = false
timeout = 900                           # seconds per leek
threads = 0                             # fight workers (0: every CPU)
mode = "jit"                            # interpreter | jit | plugin
pools = "auto"                          # opponents: auto (lab ledger, else suite files) | ledger | corpus | none
# ledger = "host=/path port=5433 user=postgres dbname=leekwars"   # default: $LEEKWARS_LAB_DB, else the user-level cluster
# suites_dir = "/path/to/leekwars-private/suites"                 # default: $LEEKWARS_PRIVATE/suites, else from fights_dir
level_gap = 10                          # opponents within this many levels (widened when too few)
max_opponents = 40                      # per fight type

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
