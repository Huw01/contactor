# Ops / Cost / Anomaly insights (Insights Team 4/4)

Read-only, zero-wake. Nothing here calls the Tesla API or needs a secret.
Labels: **measured** = read from code or run on the temp DB, **inferred** = follows from it, **guess** = tunable prior.

| file | what |
|---|---|
| queries.sql | 21 SQLite queries against the raw store (store.rs SCHEMA_SQL) |
| verify.py | the check below. Run: `python3 insights/ops-anomalies/verify.py` (exit 0 = PASS) |

## What the schema can and cannot see (measured, store.rs + engine.rs)

- SQLite holds CreatedAt (`samples.ts` / `events.ts`), IsResend (`samples.resend`), connectivity events (`events.kind='connectivity'`), raw PackVoltage, and the open episode in `state`.
- `contactor serve` rebuilds Trip, ParkSession, ChargeSession, Location, and WeatherObs nodes from `samples` and `weather_cache`.
- `samples.recv_ts` is the time a row was stored. These queries group by CreatedAt (`samples.ts`). The example config requests `BMSState`. A REST-call ledger is still absent and tagged `[Needs Schema/Field Addition: events kind='api_call' ledger]`.
- An overnight park stays open until the next drive. The morning soak query reads SQLite (B2).

## TLC predicates every query enforces

| predicate | rule | where |
|---|---|---|
| Bus bands (HvContactorPrecharge, BusBand) | <200 V Collapsed/open, 200-330 V Ramping, >=330 V Nominal | S1d, S2*, S3c, B1, B2, B4 |
| Ramp is not load sag | a 200-330 V frame counts as precharge only at \|PackCurrent\| < 20 A (LFP sags under load, inferred) | S2b, S2c |
| ContactorMatchesPhase / NoStaleContactorVoltage | open bus never coexists with speed > 1 or charging power > 0 | S2d, B4 |
| ValidOpenEpisodes / EpisodeMatchesPhase | no Trip+Park open together, Charge needs Park, a Trip open longer than 12 h is stuck | S3e |
| PassiveSoakIs passive | drain only with no charging and no drive in the window | B2 |
| Offline buffer (IsResend, CreatedAt) | gaps measured on live frames, covered by resend rows or not, sleep excluded by bus < 200 V | S3c, S3d |

## Catalog

Status: **Ready Today** = every signal the query reads is in `config/vehicle-fields.example.json`, or the query reads only columns the store always has. **Needs Field Addition** = a signal the query reads is absent from that file. A Ready Today query still returns 0 rows when the car has not sent that signal.

| id | insight (what it reveals) | min data | status |
|---|---|---|---|
| S1a | Monthly signal bill vs the $10 credit, with month-end projection and RED/AMBER/OK | 1 day of samples | Ready Today |
| S1b | Which fields eat the budget (14 d) and which to throttle with minimum_delta | 1 day | Ready Today |
| S1c, S3a | Link sessions per day by cellular / wifi, short sessions, zero-length blips, open sessions | connectivity events | Ready Today |
| S1d, S1e | Car-side wake audit: open-bus first frame after 30 min silence, purpose (drive / charge / precondition / idle_short_wake), $0.02 each if it were ours | 3 wakes | Ready Today |
| S2a | Daily histogram of the three voltage bands, plus frames live code would wrongly call closed | 1 day | Ready Today |
| S2b | Precharge ramp events with duration and SLOW / UNOBSERVED / OK verdict | 1 wake | Ready Today |
| S2c | Aborted or stalled precharge | 1 event | Ready Today |
| S2d | Impossible frames: open bus while moving or charging | 1 event | Ready Today |
| S2e | BMSState Fault / Weld flags | a Fault or Weld `BMSState` sample. The example config requests field 160 | Ready Today. The seeded check sees 0 rows before one is inserted |
| S3b | Disconnect hotspots on the place grid (`loc-%.3f_%.3f`) | 3 drops per cell | Ready Today |
| S3c | CreatedAt gap detector: sleep vs recovered_by_resend vs partial_overflow_suspect vs silent_hole | 1 gap | Ready Today |
| S3d | IsResend bursts per hour of CreatedAt. `recv_ts` is stored; this query does not report latency | resend rows | Ready Today |
| S3e | Open-episode proxies: trip and park both open, charge without park, trip stuck open | state table | Ready Today |
| S3f | Log-follow cursor (byte offset the follower resumes from) | meta row | Ready Today |
| S4a, S4b | Exact OTA moments from raw Version, and signal / open-bus volume 7 d before vs after | 1 OTA, 7 d after | Ready Today |
| B1 | Morning 1/4: SoC, range km, cabin and outside temp, HV band, each with age | any data | Ready Today |
| B2 | Morning 2/4: passive soak from 21:00 at `tz_offset_s` to now | 1 night | Ready Today |
| B4 | Morning 4/4: one-shot anomaly sweep, 24 h, returns all_clear when quiet | any | Ready Today |

Morning Brief pack = B1, B2, and B4, all SQL. None wake the car.

## Verification (measured)

- Temp DB built from store.rs SCHEMA_SQL (regex-extracted, not retyped).
- 21/21 SQLite queries execute on an empty DB and on a seeded DB (59 checks, exit 0).
- The seeded DB is synthetic and shaped like the live feed (day-one wake 60.46 V to 359.59 V, resend bursts, cellular/wifi/blank-interface connectivity, firmware change). Each detection is asserted, e.g. S2b measures the ramp as 4 s, S2c finds the aborted precharge, S3c yields all four gap verdicts, B2 computes a 0.4 kWh drain.
- S2e is shown to return 0 rows today and exactly 1 once a BMSState=Fault sample is inserted.
- All SQL is read-only (checked by regex).

## Cost model (guess)

$1 per 150,000 streamed signals is the pitot README's number. developer.tesla.com says streaming signals are billed per signal but the page text I fetched did not show the rate. Set usd_per_signal in S1a / S1b to the figure on your billing page. Billing counts requests under HTTP 500; contactor sends none, so REST commands and wakes from us are 0 (the engine calls Open-Meteo only).

## Caveats

- Fleet Telemetry sends on change, so quiet is not always loss. S3c uses the bus band to separate sleep from holes; silent_hole can still be a consumer or logger outage, not Tesla (inferred).
- samples is INSERT OR IGNORE, so duplicate resends vanish and signal counts undercount billed signals (inferred).
- The 330 V line is a TLC band, not something the car reports. Until BMSState is streamed, S2b/S2c verdicts are voltage-only.
- S4a reads the Version sample, so the OTA moment is the first stored frame of the new version.
