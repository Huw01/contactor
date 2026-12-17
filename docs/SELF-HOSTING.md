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
2. Everything private is found through one variable, `CONTACTOR_DATA_DIR` (default `~/.contactor`). The engine and `contactor serve` (the dashboard) both read it. Neither one reads a `.env` inside the checkout; `contactor serve` warns and ignores one if it finds it.
3. `make up` refuses to start if `CONTACTOR_DATA_DIR` resolves inside the checkout.
4. `.gitignore` blocks `.env*`, `*.db`, `*.pem`, `*.key`, `*.log`, `data/`, `tools/`. `make privacy-check` and the pre-commit hook (`make install-hooks`) scan for VINs, GPS pairs, tokens and your personal terms (your name, home street, real VIN) from `$CONTACTOR_DATA_DIR/privacy-denylist.txt`, `./.privacy-denylist.local` (git-ignored) or the `PRIVACY_DENYLIST` CI secret. Those never enter git, so the guard knows your secrets without publishing them. With no denylist at all the guard fails closed (exit 2); `--public-only` skips personal terms, for fork PRs where the CI secret is absent.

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
make test            # Rust tests + VIN decoder + API schema + query packs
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

Copy [config/contactor.env.example](../config/contactor.env.example) into `$CONTACTOR_DATA_DIR/.env`. `contactor serve` uses keys prefixed `DASHBOARD_`, `SQLITE_`, `PRIVACY_`, and `CONTACTOR_`. The ingest process uses `CONTACTOR_DATA_DIR`, `CONTACTOR_DB`, `SQLITE_DB_PATH`, `CONTACTOR_LOG`, `CONTACTOR_ENV_FILE`, and `CONTACTOR_OFFLINE`.

| Key or flag | Role |
|---|---|
| `DASHBOARD_HOST`, `DASHBOARD_PORT`, `DASHBOARD_MODE` | Bind, port, and `auto` / `replay` / `live`. Host must be `127.0.0.1` unless `CONTACTOR_IN_CONTAINER=1`. |
| `SQLITE_DB_PATH`, `CONTACTOR_DB` | SQLite file. Serve prefers `SQLITE_DB_PATH`. The engine prefers `CONTACTOR_DB`. Default is `$CONTACTOR_DATA_DIR/raw_telemetry.db`. |
| `CONTACTOR_TILES_DIR`, `--tiles-dir` | Directory of `*.pmtiles` archives. Default `~/.local/share/contactor/tiles`. |
| `CONTACTOR_FIXTURE`, `--fixture` | Replay fixture file, in place of the embedded one. |
| `CONTACTOR_DASHBOARD_DIR`, `--dashboard-dir` | Dashboard tree on disk, in place of the embedded pages. |
| `CONTACTOR_VEHICLES_REGISTRY`, `--vehicles` | `registry.json` on disk, in place of the embedded registry. |
| `CONTACTOR_TZ` | Dashboard civil time: an IANA time zone name, together with that zone's UTC offset and daylight-saving rule. |
| `PRIVACY_MODE`, `--privacy` | Omits lab-map locations. Snapshot redaction stays on either way. |
| `--home LAT,LON` | Home for the 500 m geofence. Default: the most visited place. |
| `--vin VIN` | Which car to read. Default: the most recently seen. |

Fetch a map extract (only the bbox you pass is sent; a car position is never read):

```bash
contactor tiles fetch --bbox W,S,E,N --maxzoom 14
```

## 5. Share screenshots safely

```bash
./engine/target/release/contactor serve --mode live --privacy
```

Snapshot redaction is always on: VINs are masked, coordinates on the snapshot are jittered, and points within 500 m of home are dropped. `/api/health` always reports `"privacy": true`. `--privacy` (or `PRIVACY_MODE=true`) only omits lab-map locations from `/api/car`, `/api/charges`, `/api/timeline`, and `/api/drives/{id}/track`. Without the flag, the lab map on localhost can show the newest fix. Screenshots in `docs/assets/` come from the synthetic replay, never from live data.

## 6. What it costs: zero-wake math

Streaming is the cheap path. Waking is the expensive one. Rates below are the project's working numbers (data $0.002/request, command $0.001, wake $0.02, streaming about $1 per 150,000 signals, $10 monthly credit). The streaming rate is a guess: confirm the price on your developer.tesla.com billing page and set `usd_per_signal` in the ops-anomalies queries to match.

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
| Dashboard shows "replay" in live mode | No `raw_telemetry.db` in `$CONTACTOR_DATA_DIR` yet. Start the engine first. |
| `warning: ignoring …/.env` | You have a `.env` inside the checkout. Move it to `$CONTACTOR_DATA_DIR/.env` and delete the copy. |
| `make up` refuses | `CONTACTOR_DATA_DIR` is unset or inside the repo. |
| `make verify-tla` says tools missing | `make tools` (add `WITH_JDK=1` if you have no Java 17+). |
| Port 8767 busy | `make demo PORT=8800` |
