# Self-hosting Contactor

Contactor is built so that **the code you pull and the data you collect can never share a folder**. This guide sets that up, connects your own car, and runs it on a Mac mini (launchd) or in Docker Compose.

> Only read data. Contactor never sends a command to your car, and it never wakes it. See [SECURITY.md](../SECURITY.md).

## The Two-Directory Rule

| | Directory | What lives there | In git? |
|---|---|---|---|
| **Framework** (public) | `~/src/contactor` | Rust engine, dashboard, TLA+ models, physics, query packs, vehicle specs, docs | yes, this repo |
| **Runtime data** (private) | `~/.contactor/` or `$CONTACTOR_DATA_DIR` | `.env`, `raw_telemetry.db` (+WAL), `server.log`, mTLS certs, Fleet API keys, your real fleet-telemetry config, your privacy denylist | **never** |

Rules that follow from it:

1. Update the framework with `git pull` in `~/src/contactor`. You never edit tracked files to configure your car.
2. The data directory is `--data-dir`, else `CONTACTOR_DATA_DIR`, else `~/.tesla/telemetry` when that directory already contains `raw_telemetry.db`, else `~/.contactor`, else `./data` when `HOME` is unset. `contactor serve` reads the `.env` in that directory, or `CONTACTOR_ENV_FILE` when that variable is set in the process environment. The ingest process does its work from the process environment and its flags. A `.env` inside the git checkout is ignored; `contactor serve` warns when it finds one.
3. `make up` refuses to start if `CONTACTOR_DATA_DIR` resolves inside the checkout.
4. `.gitignore` blocks `.env`, `.env.*`, `*.db`, `*.db-*`, `*.pem`, `*.key`, `*.log`, `data/`, `logs/`, `tools/`, `*.glb`, `*.pmtiles`, and `*.mp4`. `make privacy-check` and the pre-commit hook (`make install-hooks`) scan for VINs, GPS pairs, tokens, and personal terms. A denylist is any one of `PRIVACY_DENYLIST`, `PRIVACY_DENYLIST_FILE` (default `./.privacy-denylist.local`, git-ignored), `${XDG_CONFIG_HOME:-~/.config}/contactor/privacy-denylist`, or `$CONTACTOR_DATA_DIR/privacy-denylist.txt`. Those never enter git. With no denylist the guard fails closed (exit 2). `--public-only` and `--no-personal` are the same switch and skip personal terms, for fork PRs where the CI secret is absent.

Create the private directory once:

```bash
export CONTACTOR_DATA_DIR="$HOME/.contactor"      # add to ~/.zshrc
mkdir -p "$CONTACTOR_DATA_DIR"/{certs,keys,logs}
chmod 700 "$CONTACTOR_DATA_DIR" "$CONTACTOR_DATA_DIR"/{certs,keys}
cp ~/src/contactor/config/contactor.env.example "$CONTACTOR_DATA_DIR/.env"
chmod 600 "$CONTACTOR_DATA_DIR/.env"
```

Layout of the private directory:

```
~/.contactor/
├── .env                      # settings + secrets (chmod 600)
├── raw_telemetry.db(-wal)    # every raw sample (SQLite, WAL). This is the telemetry store.
├── logs/server.log           # fleet-telemetry JSON lines the engine follows (+ launchd logs)
├── fleet-telemetry.json      # YOUR copy of config/vehicle-fields.example.json (real VIN + hostname)
├── certs/                    # mTLS server cert, key, CA
├── keys/                     # Fleet API private key (if you ever sign commands)
└── privacy-denylist.txt      # lines of "SEVERITY regex" the privacy guard must never see in git
```

## 1. Try it with no car

```bash
git clone https://github.com/Huw01/contactor.git ~/src/contactor && cd ~/src/contactor
make demo            # synthetic cold-climate winter replay on http://127.0.0.1:8767
make test            # lint, Rust tests, synthetic self-test, VIN decoder, API schema, query packs
```

Needs Rust 1.85+: the demo, the engine and the dashboard are all one binary. No Tesla account. Replay mode serves the bundled synthetic fixture. SQLite is the only database.

## 2. Connect your own Tesla

Fleet API facts change; check [developer.tesla.com](https://developer.tesla.com/docs/fleet-api) before each step. You sign in, pass two-factor and submit the developer form yourself. Nothing in this repo does it for you.

1. **Domain and public key.** Pick an HTTPS domain you control (GitHub Pages or Cloudflare Pages). Generate a P-256 key pair into `$CONTACTOR_DATA_DIR/keys/`. Host **only the public key** at `https://<domain>/.well-known/appspecific/com.tesla.3p.public-key.pem`.
2. **Register an app** at developer.tesla.com. Origin = your domain. Request the smallest scopes: `openid`, `offline_access`, `vehicle_device_data`. Add `vehicle_cmds` only if Tesla rejects your telemetry-config push without it (newer cars require a signed push through `tesla-http-proxy`, see step 5). Contactor itself never sends commands.
3. **OAuth tokens.** Do the authorization-code flow once. Put `TESLA_CLIENT_ID` / `TESLA_CLIENT_SECRET` in `$CONTACTOR_DATA_DIR/.env` and keep refresh tokens in the same private directory (or a vault). Those `TESLA_*` names are for the Fleet setup tooling you run yourself (developer.tesla.com, vehicle-command, fleet-telemetry). The `contactor` binary does not read them. Never paste them into chat, issues, or git.
4. **Virtual key pairing.** On your phone open `https://tesla.com/_ak/<your-domain>` and approve the key in the Tesla app. Needed for signed requests on 2021+ cars.
5. **Push the telemetry config.** Copy `config/vehicle-fields.example.json` to `$CONTACTOR_DATA_DIR/fleet-telemetry.json`, set your VIN, hostname and CA, then push it with Tesla's [vehicle-command](https://github.com/teslamotors/vehicle-command) proxy (`tesla-http-proxy` on localhost) or the documented endpoint. Run Tesla's [fleet-telemetry](https://github.com/teslamotors/fleet-telemetry) server with its JSON-lines log pointed at `$CONTACTOR_DATA_DIR/logs/server.log`.
6. **First read-only check** before anything else: confirm lines appear in `server.log` without you ever calling a wake endpoint.
7. **Start the engine, then the dashboard** (below).

## 3. Run it

### Option A: Mac mini with launchd (the daily-driver setup)

```bash
cd ~/src/contactor
(cd engine && cargo build --release --locked)
./engine/target/release/contactor --init                       # creates the SQLite schema in $CONTACTOR_DATA_DIR and drops a legacy outbox table if one is present
deploy/macos/render.sh                                         # renders com.contactor.{engine,dashboard}.plist (same binary) into ~/Library/LaunchAgents
# then run the two "launchctl bootstrap ..." lines it prints
```

Both agents run as your user, log to `$CONTACTOR_DATA_DIR/logs/`, and restart on crash. The dashboard binds `127.0.0.1:8767` only. To update: `git pull && (cd engine && cargo build --release --locked)` then `launchctl kickstart -k gui/$(id -u)/com.contactor.engine` and `.../com.contactor.dashboard`.

### Option B: Docker Compose

```bash
export CONTACTOR_DATA_DIR="$HOME/.contactor"
make up                                  # dashboard only, http://127.0.0.1:8767
COMPOSE_PROFILES=live make up            # also the engine following server.log
```

Both services use one image (`deploy/docker/Dockerfile`, the single `contactor` binary). The build copies `dashcam/` (a path dependency of `engine`) and the dashboard tree the binary embeds, including the committed wasm packages. `physics/` is not copied. MapLibre and the other vendor files are served from `/dashboard/vendor` inside the image. The dashboard container runs `contactor serve`, mounts the private directory, reads SQLite only, and publishes only `127.0.0.1:8767`. The `live` profile runs `contactor --follow` against the same directory. Treat the first `make up` as a smoke test on your machine.

### Remote access

There is none built in, on purpose. If you need your phone away from home, put an authenticated tunnel or reverse proxy (Tailscale, Cloudflare Access) in front of `127.0.0.1:8767`. Never publish the port.

## 4. Settings the binary reads

Copy [config/contactor.env.example](../config/contactor.env.example) into `$CONTACTOR_DATA_DIR/.env`. `contactor serve` parses that file. Keys prefixed `DASHBOARD_`, `SQLITE_`, `PRIVACY_`, and `CONTACTOR_` in the process environment override the file. The ingest process does not parse the file. It reads `CONTACTOR_DATA_DIR`, `CONTACTOR_DB`, `SQLITE_DB_PATH`, `CONTACTOR_LOG`, and `CONTACTOR_OFFLINE` from its own environment, and `--data-dir`, `--db`, `--log`, and `--offline` from the command line. Launchd and Compose set those. `CONTACTOR_ENV_FILE` tells serve which file to parse; it has to be in the process environment, because the path is chosen before the file is read. `TESLA_*` names in the example are for the Fleet setup tools you run yourself. The `contactor` binary does not read them.

| Key or flag | Role |
|---|---|
| `DASHBOARD_HOST`, `DASHBOARD_PORT`, `DASHBOARD_MODE` | Bind, port, and `auto` / `replay` / `live`. Host is `127.0.0.1` or `localhost`. `0.0.0.0` is accepted only when `CONTACTOR_IN_CONTAINER=1`. Unset mode is `replay`. `auto` serves the database once it contains a trip, and the replay demo until then. |
| `SQLITE_DB_PATH`, `CONTACTOR_DB` | SQLite file. Serve prefers `SQLITE_DB_PATH`, then `CONTACTOR_DB`. The engine prefers `CONTACTOR_DB`, then `SQLITE_DB_PATH`. Default is `$CONTACTOR_DATA_DIR/raw_telemetry.db`. `--db` wins over both. |
| `CONTACTOR_TILES_DIR`, `--tiles-dir` | Directory of `*.pmtiles` archives. Default `~/.local/share/contactor/tiles` (`.local/share/contactor/tiles` when `HOME` is unset). |
| `CONTACTOR_FIXTURE`, `--fixture` | Replay fixture file, in place of the embedded one. |
| `CONTACTOR_DASHBOARD_DIR`, `--dashboard-dir` | Dashboard tree on disk, in place of the embedded pages. |
| `CONTACTOR_VEHICLES_REGISTRY`, `--vehicles` | `registry.json` on disk, in place of the embedded registry. |
| `CONTACTOR_TZ`, `--tz` | Civil time. Unset uses the host zone: the `TZ` environment variable, otherwise the `/etc/localtime` symlink target, otherwise `UTC`. An explicit zone is `America/Toronto` (standard offset -05:00, `north_america` daylight saving) or `NAME,±HH:MM,north_america\|europe\|none`. |
| `PRIVACY_MODE`, `--privacy` | `1`, `true`, `yes`, or `on` omits lab-map locations. Snapshot redaction stays on either way. |
| `--home LAT,LON` | Home for the 500 m geofence. Finite lat in [-90, 90] and lon in [-180, 180]. Default: the most visited place. |
| `--vin VIN` | Which car to read. Default: the most recently seen. |
| `CONTACTOR_API_LOG` | When this variable is set in the process environment, serve logs each request method and path to stderr. |
| `CONTACTOR_OFFLINE`, `--offline` | `1` or `true` in the ingest process environment skips Open-Meteo. Cached weather is still read. |

Fetch a map extract (only the bbox you pass is sent; a car position is never read):

```bash
contactor tiles fetch --bbox W,S,E,N --maxzoom 14
```

## 5. Share screenshots safely

```bash
./engine/target/release/contactor serve --mode live --privacy
```

Snapshot redaction is always on: VINs are masked, coordinates on the snapshot are jittered, and points within 500 m of home are dropped. `/api/health` always reports `"privacy": true`. `--privacy` (or `PRIVACY_MODE` set to `1`, `true`, `yes`, or `on`) omits lab-map locations on `/api/car`, `/api/charges`, and `/api/timeline`. `/api/drives/{id}/track` then returns 404 `{"error":"location_omitted","reason":"privacy"}`. With the flag off, the lab map on localhost can show the newest fix. Screenshots in `docs/assets/` come from the synthetic replay.

## 6. What it costs: zero-wake math

Streaming is the cheap path. Waking is the expensive one. `insights/ops-anomalies/queries.sql` defaults `usd_per_signal` to `1.0/150000.0` and `credit_usd` to `10`. The data, command, and wake rates below ($0.002, $0.001, $0.02) are working numbers for the arithmetic in this table: confirm them on your developer.tesla.com billing page and set `usd_per_signal` in that query pack to match.

| Pattern | Math | Per month |
|---|---|---|
| **Contactor (streaming, 0 wakes, 0 commands)** | 25,000 signals/day × 30 = 750,000 signals ÷ 150,000 × $1 | **about $5.00**, inside the $10 credit |
| Poll cached data every 15 min | 96 × 30 = 2,880 requests × $0.002 | $5.76 |
| Poll plus one wake per day | $5.76 + 30 × $0.02 | $6.36 |
| Wake plus poll every 15 min while awake | 96 × 30 × ($0.002 + $0.02) | $63.36 |

A wake is 10 times the price of a data request, and waking also drains the 12 V battery and blocks sleep. Contactor makes no REST calls to Tesla at all, so its wake bill is $0.00. Set a billing limit on your developer account: when it is exceeded, Tesla removes your telemetry streaming configs and does not restore them.

## Troubleshooting

| Symptom | Fix |
|---|---|
| Dashboard shows "replay" when you expected live data | No `raw_telemetry.db` yet, or `auto` and the database has no trip. Start the engine and ingest a drive. `contactor serve --mode live` with no database file exits. `DASHBOARD_MODE=live` with no file falls back to replay and prints where it looked. |
| `warning: ignoring …/.env` | You have a `.env` inside the checkout. Move it to `$CONTACTOR_DATA_DIR/.env` and delete the copy. |
| `make up` refuses | `CONTACTOR_DATA_DIR` is unset or inside the repo. |
| `make verify-tla` says tools missing | `make tools` (add `WITH_JDK=1` to install Temurin 21; any Java 17+ already on `PATH` is enough). |
| Port 8767 busy | `make demo PORT=8800` |
