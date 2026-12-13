# Pitot: physical-model validity layer on top of Contactor

Goal: treat the Model Y as a rolling aero + thermal testbed, with every physics sample admitted only
through a gate that TLC has proven against Contactor's verified episode / HV-bus / context state machine.

Claim labels: **measured** (ran it or read it), **inferred** (follows from what was measured), **guess** (prior, to be fitted).

## Files

| path | what |
|---|---|
| PitotPhysics.tla | the layer. `EXTENDS TeslaMetagraph` (live Contactor spec, loaded via -DTLA-Library, never copied) |
| PitotPhysics.cfg | 16 invariants: 6 Contactor invariants re-checked under the composed spec + 10 physics invariants; deadlock check ON (= NoDeadlock) |
| regen.sh | runs TLC on clean, every mutant, every gate witness in parallel (`JOBS`, default = CPU count); summaries print in a fixed order; exits 1 if clean breaks, a mutant survives, or a gate never opens |
| regen-selftest.sh | runs regen.sh on a temp copy: parallel output must equal `JOBS=1`, and an injected surviving mutant plus a vacuous witness must exit 1 |
| mutant/<name>/ | one injected silent-corruption bug each, with MUTATION.md (diff + story) and tlc-*.log |
| witness/*.cfg | "this gate never opens" claims that MUST be violated (proves the invariants are not vacuous) |
| logs/summary.tsv, logs/tlc-clean.log | last run |

Regenerate: `physics/pitot/regen.sh` (Temurin 21 + tla2tools.jar under tools/). The 16 TLC runs are tiny (at most 10k states), so wall time is JVM start-up: they run `JOBS` at a time with a fast-start JVM (`TLC_JVM_OPTS`, default `-XX:+UseSerialGC -XX:TieredStopAtLevel=1 -Xshare:auto`) and `-noGenerateSpecTE`. Measured 35.1 s -> 6.0 s median (7 alternating runs, 8 cores, loaded box). Set `TLC_JVM_OPTS=-XX:+UseParallelGC` if the state space ever grows past start-up cost.

## Model

New variables (on top of Contactor's phase, conn, contactor, episode, ctx, chargeCtx, cache, bindStale, snapVolt, buffered):

| var | values | meaning |
|---|---|---|
| speed | Stopped / Creep / Moving | VehicleSpeed vs the CdA noise floor |
| heading | None / Present | latest GpsHeading exists. **Latched** by delivery_policy "latest", so not proof of motion |
| wxAge | Fresh / Aged | Open-Meteo obs still describes where the car is now (10 km / 15 min window, guess) |
| hvac | Off / On | HVAC or preconditioning drawing power (observed only, Tesla Lab sends nothing) |
| chgPwr | Zero / Live | latest DC/ACChargingPower. **Latched** after unplug until a new frame says 0 |
| aeroBad, thermBad, pwrBad | records of booleans | ghosts: latch TRUE if a sample entered a model while a physical precondition was false |

The trick that keeps the invariants honest: **gates** are written in what the Rust consumer can see
(ActiveEpisode variant, ctx binding, latched telemetry values, `Classify` from episode + HVAC flag);
**invariants** are written in ground truth (phase, contactor, real motion, `PhysRegime` from the heat sources
that really act). A mutant gate that reads the wrong thing breaks a truth invariant.

Follow rules when a Contactor action fires: speed resets to Stopped outside Driving; heading stays latched;
wxAge goes Fresh on a new PlaceWx cache, Aged when the cache leaves PlaceWx; hvac goes Off when the bus opens;
chgPwr goes Live when charging starts and stays latched on unplug.

### Physics invariants (all hold on the clean spec, measured)

| layer | invariant | rule |
|---|---|---|
| Aero | AeroOnlyOnTrip | CdA samples only while Driving with contactors Closed |
| Aero | AeroOnlyMoving | never from a stationary / creeping car (latched heading does not count) |
| Aero | AeroWeatherFresh | rho, wind from a fresh obs bound to this trip for where the car is NOW |
| Thermal | ThermalClosedBus | no open-contactor (~60 V, waking) sample in steady-state thermal estimates |
| Thermal | ThermalAmbientBound | no sample before Place + Open-Meteo is bound to the episode, or after it aged |
| Thermal | ThermalRegimeTruthful | regime tag = the heat sources really acting |
| Thermal | PassiveSoakIsPassive | Soak never has HVAC on, a charger, or a drive unit running |
| Power | PowerClosedBus | P = V·I only on the >= 200 V bus |
| Power | PowerNoChargeInDrive | Trip balance never carries a latched charging-power term |
| Power | PowerRegimeTruthful | balance regime tag = physical regime |

Plus Contactor's TypeOK, ValidOpenEpisodes, EpisodeMatchesPhase, NoStaleContactorVoltage, EpisodeContextValid,
ContactorMatchesPhase re-checked under the composed spec (the pitot layer never edits Contactor state), and NoDeadlock.

## Verification (measured, TLC2 2026.12.11, Temurin 21, 1 worker, BFS so traces are shortest)

| Run | Result | States (generated / distinct) | Depth | Counterexample (shortest, BFS) |
|---|---|---|---|---|
| clean | No error has been found | 10164 / 1603 | 19 | — |
| mutant:aero-stale-wx | Invariant AeroWeatherFresh is violated | 3947 / 893 | 12 | Initial → PCarWakes → PLinkComes → PContactorsClose → PSeeLocation → PCacheWeather → PDriverStartsDriving → PBindContext → SpeedFrame → HeadingFrame → WeatherAges → AdmitAero |
| mutant:aero-stationary | Invariant AeroOnlyMoving is violated | 3928 / 888 | 12 | Initial → PCarWakes → PLinkComes → PContactorsClose → PSeeLocation → PCacheWeather → PDriverStartsDriving → PBindContext → SpeedFrame → HeadingFrame → SpeedFrame → AdmitAero |
| mutant:pwr-charge-overlap | Invariant PowerNoChargeInDrive is violated | 471 / 174 | 8 | Initial → PCarWakes → PLinkComes → PContactorsClose → PChargingStarts → PChargingEnds → PDriverStartsDriving → AdmitPower |
| mutant:pwr-open-contactor | Invariant PowerClosedBus is violated | 487 / 177 | 8 | Initial → PCarWakes → PLinkComes → PContactorsClose → PCarFallsAsleep → PCarWakes → PLinkComes → AdmitPower |
| mutant:therm-charge-as-soak | Invariant PowerRegimeTruthful is violated | 60 / 38 | 6 | Initial → PCarWakes → PLinkComes → PContactorsClose → PChargingStarts → AdmitPower |
| mutant:therm-charge-as-soak:only-PassiveSoakIsPassive | Invariant PassiveSoakIsPassive is violated | 900 / 322 | 9 | Initial → PCarWakes → PLinkComes → PContactorsClose → PSeeLocation → PCacheWeather → PBindContext → PChargingStarts → AdmitThermal |
| mutant:therm-charge-as-soak:only-ThermalRegimeTruthful | Invariant ThermalRegimeTruthful is violated | 900 / 322 | 9 | Initial → PCarWakes → PLinkComes → PContactorsClose → PSeeLocation → PCacheWeather → PBindContext → PChargingStarts → AdmitThermal |
| mutant:therm-unbound-ambient | Invariant ThermalAmbientBound is violated | 19 / 15 | 5 | Initial → PCarWakes → PLinkComes → PContactorsClose → AdmitThermal |
| witness:NeverAero | Invariant NeverAero is violated | 1496 / 424 | 10 | Initial → PCarWakes → PLinkComes → PContactorsClose → PSeeLocation → PCacheWeather → PDriverStartsDriving → PBindContext → SpeedFrame → HeadingFrame |
| witness:NeverChargeThermal | Invariant NeverChargeThermal is violated | 340 / 132 | 8 | Initial → PCarWakes → PLinkComes → PContactorsClose → PSeeLocation → PCacheWeather → PBindContext → PChargingStarts |
| witness:NeverDriveThermal | Invariant NeverDriveThermal is violated | 347 / 136 | 8 | Initial → PCarWakes → PLinkComes → PContactorsClose → PSeeLocation → PCacheWeather → PDriverStartsDriving → PBindContext |
| witness:NeverPowerCharge | Invariant NeverPowerCharge is violated | 16 / 12 | 5 | Initial → PCarWakes → PLinkComes → PContactorsClose → PChargingStarts |
| witness:NeverPowerDrive | Invariant NeverPowerDrive is violated | 15 / 11 | 5 | Initial → PCarWakes → PLinkComes → PContactorsClose → PDriverStartsDriving |
| witness:NeverPreheat | Invariant NeverPreheat is violated | 342 / 134 | 8 | Initial → PCarWakes → PLinkComes → PContactorsClose → PSeeLocation → PCacheWeather → PBindContext → HvacToggles |
| witness:NeverSoak | Invariant NeverSoak is violated | 126 / 63 | 7 | Initial → PCarWakes → PLinkComes → PContactorsClose → PSeeLocation → PCacheWeather → PBindContext |

- Clean: 0 violations across 16 invariants + deadlock; 1603 distinct / 10164 generated / depth 19 (Contactor alone: 157 / 550 / 13).
- Every mutant is caught. `therm-charge-as-soak` changes the shared `Classify`, so TLC first hits the power layer
  (depth 6); re-run with only the thermal rules, PassiveSoakIsPassive and ThermalRegimeTruthful each catch it at depth 9.
- Every gate opens (7 witnesses violated, depth 5–10), so no physics invariant holds vacuously.
- No chart: 1603 states is over the statechart skill's 500-state drawing budget. Contactor's 9-state chart still describes the lifecycle.

### Replayed against the real consumer code (measured, read-only)

- **aero-stale-wx shape exists in live code** (consumer.py ~L329–344, telemetry-rs engine.rs ~L480–505): trip
  `avg_headwind_kmh` uses the departure-point Open-Meteo obs for the whole trip, plus an arrival obs only when
  start→end is > 20 km straight-line (split at half time). Fine as a descriptive trip stat; it must NOT feed a CdA fit (AeroWeatherFresh).
- aero-stationary does NOT exist there: headings are time-aligned with VehicleSpeed and dropped below 15 km/h.
- pwr-open-contactor guard exists: `PackVoltageReading::classify` with `MIN_PACK_VOLTAGE_V = 200.0` in domain.rs.
- No CdA / thermal / energy-balance code exists yet, so the other mutants are design guards, not live bugs (inferred).

## Equations (moist-air density and wind match ingest_snapshot.py and telemetry-rs weather.rs, measured)

```
e_s(T)  = 6.1078 * 10^(7.5 T / (T + 237.3))          hPa, Tetens
p_v     = RH/100 * e_s * 100                          Pa
p_d     = P_hPa * 100 - p_v
rho     = p_d / (287.058 T_K) + p_v / (461.495 T_K)   kg/m3
h       = W cos(theta_from - psi)                     headwind (+) / tailwind (-), W = wind_speed_10m
c       = |W sin(theta_from - psi)|                   crosswind
v_air   = v_g + h_1m,  h_1m ≈ k * h, k ≈ 0.7–0.8      (10 m → car height log-law scale: guess)
P_aero  = 0.5 * rho * CdA * v_air^2 * v_g
phi     = atan(GradeEstimatePercent / 100)
P_roll  = Crr * m * g * cos(phi) * v_g               Crr from RollingResistanceCoefficient
P_grade = m * g * sin(phi) * v_g
P_inert = m_eff * a * v_g,  m_eff ≈ 1.04 m           (guess)
P_elec  = -V_pack * I_pack                            (PackCurrent: negative = discharge, positive = regen; measured on the first logged drive)
Trip:   P_elec = (P_aero + P_roll + P_grade + P_inert) / eta_dt + P_hvac + P_aux   (x eta_regen when < 0)
CdA     = 2 (eta_dt (P_elec - P_hvac - P_aux) - P_roll - P_grade - P_inert) / (rho v_air^2 v_g)
          fit by least squares over steady segments: |a| small, |grade| small, no brake, low gusts, dry
Cabin:  C_cab dT_in/dt  = UA_cab (T_amb - T_in) + Q_hvac + Q_solar
Soak:   T_in(t) = T_amb + (T_0 - T_amb) e^(-t/tau),  tau = C_cab / UA_cab   (fit on Soak windows only)
Pack:   C_pack dT_p/dt  = I^2 R_int + Q_heater - UA_pack (T_p - T_amb)      (needs ModuleTemp*, a gap)
Charge: P_wall eta_chg  = P_pack_in + P_hvac + P_heater
```

Priors (guess, to be fitted): Model Y Cd ≈ 0.22–0.23, frontal area ≈ 2.6–2.7 m², so CdA ≈ 0.57–0.62 m²; m ≈ 2,000 kg + occupants.
CdA speed floor 30 km/h (guess; the live headwind filter uses 15 km/h, measured).

## Rust gates for contactor (typestate: a model fn only takes the proof types)

```rust
// src/pitot.rs: pure, no I/O. Mirrors PitotPhysics.tla gate-by-gate.
pub const CDA_MIN_SPEED_KMH: f64 = 30.0;   // guess, tune
pub const WX_MAX_AGE_S: i64 = 900;          // 15 min
pub const WX_MAX_DIST_M: f64 = 10_000.0;    // ~Open-Meteo 0.1° cell

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Regime { Soak, Preheat, ChargeThermal, DriveThermal }

impl ActiveEpisode {
    /// = Classify in the spec. ParkCharge wins over HVAC; Driving is always DriveThermal.
    pub fn regime(&self, hvac_on: bool) -> Regime {
        match self {
            ActiveEpisode::Driving { .. } => Regime::DriveThermal,
            ActiveEpisode::Parked { charge: Some(_), .. } => Regime::ChargeThermal,
            _ if hvac_on => Regime::Preheat,
            _ => Regime::Soak,
        }
    }
}

/// Proof the HV bus is closed (>= 200 V). Only from PackVoltageReading::ClosedContactor.
pub struct ClosedBus { pub volts: f64 }
impl TryFrom<PackVoltageReading> for ClosedBus { type Error = OpenBus; /* OpenContactor(_) => Err */ }

/// Proof the ambient is bound to THIS episode and fresh for where the car is now.
pub struct FreshAmbient { pub rho: f64, pub t_amb_c: f64, pub wind_kmh: f64, pub wind_from_deg: f64 }
impl FreshAmbient {
    pub fn check(ctx: &ContextBinding, wx: &WeatherObs, here: (f64, f64), now: i64)
        -> Result<Self, AmbientReject>; // Pending | TooOld | TooFar
}

/// Proof of real motion: speed above the floor AND a heading sampled at that speed.
/// A latched GpsHeading alone never builds this.
pub struct Moving { pub v_ms: f64, pub heading_deg: f64 }
impl Moving {
    pub fn check(speed_kmh: f64, speed_at: i64, heading: (f64, i64), now: i64) -> Result<Self, MotionReject>;
}

/// Latched DC/ACChargingPower, with when it was last reported.
pub enum ChargePower { Zero, Live { kw: f64, at: i64 } }

pub fn aero_gate(ep: &ActiveEpisode, bus: ClosedBus, m: Moving, amb: FreshAmbient)
    -> Result<AeroSample, AeroReject>;        // Err(NotDriving) unless ep is Driving { trip }
pub fn thermal_gate(ep: &ActiveEpisode, hvac_on: bool, bus: ClosedBus, amb: FreshAmbient, t_in_c: f64)
    -> Result<ThermalSample, ThermalReject>;  // ThermalSample carries ep.regime(hvac_on)
pub fn power_gate(ep: &ActiveEpisode, hvac_on: bool, bus: ClosedBus, amps: f64, chg: ChargePower)
    -> Result<PowerSample, PowerReject>;      // Err(ChargeTermInTrip) if Driving && chg is Live
```

Each mutant trace becomes one Rust unit test: replay the actions as frames, assert the gate returns Err (backlog).

## Field coverage

47 configured Fleet Telemetry fields (measured from vehicle-fields.json; all 47 exist in Tesla's vehicle_data.proto, measured).
Per the parent context, 131 samples are already in the Mac mini SQLite (not re-checked here).

| Fleet Telemetry field (configured) | Used by |
|---|---|
| Location | Aero (position for Open-Meteo lookup, 10 km freshness window); episode Place binding |
| GpsHeading | Aero (headwind/crosswind decomposition). Latched value: needs VehicleSpeed above floor to count |
| VehicleSpeed | Aero (v_ground, noise floor); Power (rolling, inertial dv/dt) |
| GradeEstimatePercent | Power (grade term m·g·sinθ·v); Aero (excludes hill segments from CdA fit) |
| Gear | Gate: ActiveEpisode variant (Trip/Park) |
| Odometer | Power (distance, Wh/km); Aero (segment length) |
| RollingResistanceCoefficient | Power + Aero (Crr term, the car's own estimate) |
| RouteLine | Context only |
| DestinationName | Context only |
| DestinationLocation | Context only |
| MilesToArrival | Context only |
| MinutesToArrival | Context only |
| ExpectedEnergyPercentAtTripArrival | Power cross-check (Tesla's own prediction vs our balance) |
| PackVoltage | Gate: ≥200 V closed-contactor bus (all 3 layers); Power (P = V·I) |
| PackCurrent | Power (P = V·I); Thermal (I²R pack heating) |
| Soc | Power cross-check (ΔSoC·E_full) |
| BatteryLevel | Power cross-check |
| EnergyRemaining | Power cross-check (ΔE over segment) |
| NominalFullPackEnergyKwh | Power (E_full for ΔSoC → kWh) |
| BrickVoltageMax | Thermal/health (cell spread, LFP flat curve: weak SoC signal) |
| BrickVoltageMin | Thermal/health |
| NumBrickVoltageMax | Health only |
| NumBrickVoltageMin | Health only |
| BrickSocMinPercent | Health only |
| RatedRange | Cross-check only |
| LifetimeEnergyUsed | Power cross-check (lifetime kWh delta) |
| LifetimeEnergyChargedKwh | Charge balance |
| LifetimeDcChargeEnergyKwh | Charge balance |
| ChargeState | Gate: ParkCharge variant |
| DetailedChargeState | Gate: ParkCharge variant |
| DCChargingPower | Thermal ChargeThermal (charger heat); Power: latched after unplug → must be zeroed before Trip balance |
| ACChargingPower | Same as DCChargingPower |
| DCChargingEnergyIn | Charge balance |
| ACChargingEnergyIn | Charge balance |
| ChargeAmps | Thermal (charge I²R) |
| ChargerVoltage | Charge balance |
| FastChargerPresent | Thermal (DC fast-charge regime split) |
| FastChargerType | Context |
| ChargeLimitSoc | Context |
| BatteryHeaterOn | Thermal (Q_heater term; pack-heating regime) |
| PreconditioningEnabled | Thermal gate: Preheat regime (proxy for HVAC on) |
| DefrostMode | Thermal (HVAC max-load flag) |
| InsideTemp | Thermal (cabin T_in) |
| OutsideTemp | Thermal (car's T_out, cross-check vs Open-Meteo temperature_2m) |
| SelfDrivingMilesSinceReset | Context (FSD share) |
| MilesSinceReset | Context |
| Version | Context (firmware node) |

12 Open-Meteo vars (WX_VARS, measured):

| Open-Meteo var (WX_VARS) | Used by |
|---|---|
| temperature_2m | ρ (T), thermal T_amb |
| apparent_temperature | Context only |
| relative_humidity_2m | ρ (RH, vapour pressure) |
| dew_point_2m | ρ cross-check; frost/defrost risk |
| wind_speed_10m | v_air = v + headwind (10 m wind, needs ~0.7–0.8 log-law scale to ~1 m: guess) |
| wind_direction_10m | headwind/crosswind vs GpsHeading |
| wind_gusts_10m | Aero: exclude gusty segments from CdA fit |
| precipitation | Aero/Power: wet-road Crr; exclude from CdA fit |
| rain | Same |
| snowfall | Same (snow on road/roof) |
| surface_pressure | ρ (P) |
| weather_code | Regime filter (fog/snow/rain codes) |

### Gap fields (all verified present in fleet-telemetry vehicle_data.proto Field enum, except Elevation)

| Gap field (exists in proto, not configured) | Layer | Why |
|---|---|---|
| PedalPosition | Aero/Power | coast-down segments (pedal 0, no regen-off) are the cleanest CdA fit |
| BrakePedalPos / BrakePedal | Power | excludes friction-brake segments from energy balance |
| LongitudinalAcceleration | Power | inertial term m·a·v without differentiating 10 s VehicleSpeed |
| HvacPower | Thermal/Power | the HVAC term itself; today PreconditioningEnabled is only a proxy |
| HvacACEnabled, HvacFanSpeed, HvacAutoMode, HvacLeftTemperatureRequest, ClimateKeeperMode | Thermal | separates Preheat vs Keep/Dog mode vs plain cabin use |
| ModuleTempMax / ModuleTempMin | Thermal | LFP pack temperature: the pack heat balance has NO pack temp today (biggest gap) |
| DiMotorCurrentR / DiTorqueActualR / DiAxleSpeedR | Power | wheel power from torque·ω, isolates drivetrain efficiency |
| DiStatorTempR / DiHeatsinkTR | Thermal | drive-unit heat (and LFP heat-pump scavenging) |
| TpmsPressureFl/Fr/Rl/Rr | Power/Aero | Crr depends on tire pressure in a cold-climate winter |
| CruiseSetSpeed | Aero | flags steady-speed segments for the CdA fit |
| Elevation | Power | NOT a Fleet Telemetry field (absent from vehicle_data.proto). Use GradeEstimatePercent (configured) or the Open-Meteo `elevation` already stored on WeatherObservation |

Cost of adding ~10 of these at 10–60 s while driving 1.5 h/day: roughly 100k–200k signals/month ≈ $0.70–1.30/month
at 150,000 signals per $1 (guess; rerun estimate_cost.py with the new list). Still inside the $10 credit. No wakes: telemetry streams only while the car is awake anyway.

## Left out of the model

Numeric values (CdA, tau, Crr), segment steadiness, gust thresholds, multi-vehicle, SQLite replay, Supercharger
preconditioning on route, heat-pump scavenging, regen-limited cold pack. Each is a filter inside an admitted sample, not a lifecycle state.
