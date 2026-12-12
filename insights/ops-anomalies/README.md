# Ops / Cost / Anomaly insights (Insights Team 4/4)

Read-only, zero-wake. Nothing here calls the Tesla API, touches the Mac mini, or needs a secret.
Labels: **measured** = read from code or run on the temp DB, **inferred** = follows from it, **guess** = tunable prior.

| file | what |
|---|---|
| queries.sql | 21 SQLite queries against the raw store (store.rs SCHEMA_SQL) |
| queries.cypher | 17 Neo4j queries against what engine.rs writes |
| verify.py, verify.log | the check below. Run: python3 verify.py (exit 0 = PASS) |

## What the schema can and cannot see (measured, store.rs + engine.rs)

- SQLite is the only place with CreatedAt (it is samples.ts / events.ts), IsResend (samples.resend), connectivity events (events.kind='connectivity', body has Status and NetworkInterface) and raw PackVoltage. The graph has none of these.
- Neo4j holds episodes and snapshots: Trip, ParkSession, ChargeSession, BatterySnapshot, Place, WeatherObservation, FirmwareVersion.
- Not stored anywhere today: arrival time of a frame, an outbox, BMSState, a REST-call ledger. Those are tagged `[Needs Schema/Field Addition: ...]` in the files. Nothing else is invented.
- ParkSession stays open all night and only gets its drain numbers when you drive away (close_park). That is why the morning soak query reads SQLite (B2).

## TLC predicates every query enforces

| predicate | rule | where |
|---|---|---|
| Bus bands (HvContactorPrecharge, BusBand) | <200 V Collapsed/open, 200-330 V Ramping, >=330 V Nominal | S1d, S2*, S3c, B1, B2, B4, C2*, C4e |
| Ramp is not load sag | a 200-330 V frame counts as precharge only at \|PackCurrent\| < 20 A (LFP sags under load, inferred) | S2b, S2c |
| SnapshotClosedBus | brick spread / capacity trends only from pack_voltage_v >= 330 | C2b, C4e |
| ContactorMatchesPhase / NoStaleContactorVoltage | open bus never coexists with speed > 1 or charging power > 0 | S2d, B4 |
| ValidOpenEpisodes / EpisodeMatchesPhase | no Trip+Park open together, Charge needs Park, closed Trip/Park do not overlap | S3e, C6a, C6b, C6c |
| EpisodeContextValid | open episode pending Place/weather longer than 300 s retry is a backlog | C3b |
| PassiveSoakIsPassive | drain only with no charging and no drive in the window | B2, C4d, B2b |
| Offline buffer (IsResend, CreatedAt) | gaps measured on live frames, covered by resend rows or not, sleep excluded by bus < 200 V | S3c, S3d |

## Catalog

Status: **Ready Today** = runs on data the consumer already writes. **Needs Field Addition** = returns nothing until the named field exists.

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
| S2e, C2c | BMSState Fault / Weld flags | field 160 streaming | Needs Field Addition: BMSState (C2c also BatterySnapshot.bms_state) |
| S3b, C3a | Disconnect hotspots on the Place grid (place_id matches Neo4j), joined with parking context | 3 drops per cell | Ready Today |
| S3c | CreatedAt gap detector: sleep vs recovered_by_resend vs partial_overflow_suspect vs silent_hole | 1 gap | Ready Today |
| S3d | IsResend bursts per hour. Latency needs recv_ts | resend rows | Ready Today (latency: Needs Schema/Field Addition: samples.recv_ts) |
| S3e, C6a-C6d, C3b | Un-flushed write proxies: illegal open episodes, stuck trip, overdue snapshot, orphan charge, broken chain, unbound context | state table / graph | Ready Today (true outbox backlog: Needs Schema/Field Addition: outbox table) |
| S3f | Log-follow cursor to compare with the file on the Mac mini (rotation exposure) | meta row | Ready Today |
| S4a, S4b | Exact OTA moments from raw Version, and signal / open-bus volume 7 d before vs after | 1 OTA, 7 d after | Ready Today |
| C4a-C4f | Firmware A/B: trips, Wh/km per 5 C band, OTA delta, phantom drain per band, brick spread and capacity per SoC band, FSD share | 5+ trips per version per band | Ready Today |
| C2a, C2b | HV band of every snapshot by trigger; snapshots carrying a spread on a non-nominal bus | snapshots | Ready Today |
| B1 | Morning 1/4: SoC, range km, cabin and outside temp, HV band, each with age | any data | Ready Today |
| B2 + B2b | Morning 2/4: overnight passive soak (21:00 local to now) vs 30-day baseline | 1 night | Ready Today |
| B3 | Morning 3/4: yesterday's trips vs same-route and same-temperature baseline (Cypher) | 3 prior same-route trips | Ready Today |
| B4 | Morning 4/4: one-shot anomaly sweep, 24 h, returns all_clear when quiet | any | Ready Today |

Morning Brief pack = B1 (SQLite), B2 (SQLite) + B2b (Cypher, optional baseline), B3 (Cypher), B4 (SQLite). None wake the car.

## Verification (measured, ran 2026-12-12 in America/Toronto)

- SQLite 3.46.1, temp DB built from store.rs SCHEMA_SQL (regex-extracted, not retyped).
- 21/21 SQLite queries execute on an empty DB and on a seeded DB (59 checks, 0 FAIL, exit 0, see verify.log).
- The seeded DB is synthetic and shaped like the live feed (day-one wake 60.46 V to 359.59 V, resend bursts, cellular/wifi/blank-interface connectivity, firmware change). Each detection is asserted, e.g. S2b measures the ramp as 4 s, S2c finds the aborted precharge, S3c yields all four gap verdicts, B2 computes a 0.4 kWh drain.
- S2e is shown to return 0 rows today and exactly 1 once a BMSState=Fault sample is inserted.
- All SQL is read-only (checked by regex).
- **Not verified:** the 17 Cypher queries were never run (no Neo4j on the box, and I did not touch the live one). They were only linted: every label, relationship type and property must exist in engine.rs / domain.rs / weather.rs or carry a Needs Schema tag, parentheses balance. Syntax is written for Neo4j 5; run each once in Browser before trusting it.

## Cost model (guess)

$1 per 150,000 streamed signals is the pitot README's number. developer.tesla.com says streaming signals are billed per signal but the page text I fetched did not show the rate. Set usd_per_signal in S1a / S1b to the figure on your billing page. Billing counts requests under HTTP 500; contactor sends none, so REST commands and wakes from us are 0 (measured: telemetry-rs only calls Open-Meteo and local Neo4j).

## Caveats

- Fleet Telemetry sends on change, so quiet is not always loss. S3c uses the bus band to separate sleep from holes; silent_hole can still be a consumer or logger outage, not Tesla (inferred).
- samples is INSERT OR IGNORE, so duplicate resends vanish and signal counts undercount billed signals (inferred).
- The 330 V line is a Contactor-layer rule, not something the car reports. Until BMSState is streamed, S2b/S2c verdicts are voltage-only (ARCHITECTURE.md F2).
- FirmwareVersion.first_seen_at lags the real install by up to 6 h (snapshot cadence). S4a gives the exact moment.
- Firmware A/B is only fair inside the same temperature band; winter swings dwarf any OTA effect (inferred).
