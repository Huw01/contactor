# Security

Contactor is a **read-only** telemetry tool for your own car. A leaked Tesla key or token can unlock or drive a vehicle, so the design keeps secrets out of the code, the network and git.

## Security model

| Property | How it is enforced |
|---|---|
| **No vehicle commands** | The engine has no command code path: it follows a log file, writes SQLite, and talks to Open-Meteo. Nothing calls wake or any `/command/` endpoint. Dashboard reads are the SQLite file opened `mode=ro`. |
| **Localhost only** | The dashboard binds `127.0.0.1` or `localhost` and exits on any other `DASHBOARD_HOST`. `0.0.0.0` is accepted only when `CONTACTOR_IN_CONTAINER=1`. Docker publishes `127.0.0.1:8767` only. |
| **Read-only data access** | Live mode opens SQLite with `SQLITE_OPEN_READ_ONLY` and `PRAGMA query_only=1`. GET and HEAD are the allowed methods. Anything else returns 405. |
| **No auth, so no exposure** | The dashboard has no login. Never expose it. For remote use, put an authenticated tunnel or proxy in front. |
| **Minimal-scope Fleet API keys** | Request `openid`, `offline_access`, `vehicle_device_data`. Add `vehicle_cmds` only if Tesla requires it for your telemetry-config push, and only for that step. |
| **Secrets live outside git** | The Two-Directory Rule: `$CONTACTOR_DATA_DIR` (default `~/.contactor`) holds `.env`, tokens, keys, certs, DB. `.gitignore` blocks them; `scripts/privacy-guard.sh` scans staged and tracked files; the pre-commit hook runs it. |
| **Snapshot redaction always on** | VIN masking, GPS jitter, and the 500 m home geofence run on every snapshot. `/api/health` always reports `"privacy": true`. |
| **Lab-map locations** | `--privacy`, or `PRIVACY_MODE` set to `1`, `true`, `yes`, or `on`, omits coordinates from `/api/car`, `/api/charges`, and `/api/timeline`. `/api/drives/{id}/track` then returns 404 `{"error":"location_omitted","reason":"privacy"}`. With the flag off, localhost can show the newest fix. Snapshot redaction stays on either way. |
| **Synthetic bundled data** | The repo ships fake VINs and a synthetic replay. Real VINs and coordinates must never appear in code, tests, fixtures or screenshots. |

## Never do this

- Commit, paste, screenshot or send a private key, refresh token, client secret, `.env`, VIN or home coordinates. Refer to secrets by file path only.
- Bind the dashboard to `0.0.0.0` or port-forward it. (The only exception is the in-container bind used by `deploy/docker-compose.yml`, which Docker publishes on loopback.)
- Add a command feature without: its own scope, a log line per command, a confirmation step, and no public endpoint without authentication.

## If a secret leaks

1. **Revoke first**: rotate the client secret at developer.tesla.com, revoke the refresh token (sign out all sessions in your Tesla account), remove the virtual key from the car's Locks screen if a private key leaked, regenerate certs.
2. Then remove it from git history (`git filter-repo`) and force-push. Deleting the file in a new commit is not enough.
3. Assume anything pushed to a public repo was copied.

## Reporting a vulnerability

Use GitHub's private reporting: **Security tab → "Report a vulnerability"** on [github.com/Huw01/contactor](https://github.com/Huw01/contactor). Please do not open a public issue for a security problem, and do not include real VINs, tokens or coordinates in reports. You will get an acknowledgement within 7 days. Fixes for confirmed issues ship as a patch release with a short advisory.

## Scope

In scope: the engine, dashboard, scripts and deploy files in this repo. Out of scope: Tesla's Fleet API, `fleet-telemetry`, `vehicle-command` and your own infrastructure.
