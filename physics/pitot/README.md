# Pitot: admission gates on the episode statechart

Aero, thermal, and power samples are admitted only through gates that TLC checks against `TeslaMetagraph` (episode, HV bus, context). This directory is the spec. No Rust module implements the gates.

Claim labels: **measured** (ran it or read it), **inferred** (follows from what was measured), **guess** (prior, to be fitted).

## Files

| path | what |
|---|---|
| PitotPhysics.tla | the layer. `EXTENDS TeslaMetagraph` (live Contactor spec, loaded via -DTLA-Library, never copied) |
| PitotPhysics.cfg | 16 invariants: `PTypeOK` (includes Contactor `TypeOK`) and the five Contactor invariants re-checked under the composed spec, plus 10 physics invariants; deadlock check ON (= NoDeadlock) |
| regen.sh | runs TLC on clean, every mutant, every `only-*.cfg`, and every gate witness in parallel (`JOBS`, default = CPU count); summaries print in a fixed order; exits 1 if clean breaks, a mutant or `only-*.cfg` does not violate, or a gate never opens |
| regen-selftest.sh | runs regen.sh on a temp copy: parallel output must equal `JOBS=1`, and an injected surviving mutant, a vacuous `only-*.cfg`, and a vacuous witness must exit 1 |
| mutant/<name>/ | one injected silent-corruption bug each, with MUTATION.md (diff + story) and tlc-*.log |
| witness/*.cfg | "this gate never opens" claims that MUST be violated (proves the invariants are not vacuous) |
| logs/tlc-clean.log | last clean run; the 16-row summary is stdout, not a file |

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

Plus `PTypeOK` (which includes Contactor's `TypeOK`), ValidOpenEpisodes, EpisodeMatchesPhase, NoStaleContactorVoltage, EpisodeContextValid,
and ContactorMatchesPhase, re-checked under the composed spec (the pitot layer never edits Contactor state), and NoDeadlock.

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

## Not a Rust gate

`scripts/verify-tla.sh` (`--only pitot` and `--full`) and `physics/pitot/regen.sh` run TLC on the clean spec, the six mutants, the two `only-*.cfg` files, and the seven witnesses. `regen-selftest.sh` checks that parallel output matches `JOBS=1`, and that a surviving mutant, a vacuous `only-*.cfg`, and a vacuous witness all fail.

CdA, density, and the energy split live outside this spec. Nothing here admits those samples:

- `physics/kernel` is the longitudinal model (`ode`, `const_set`, `replay`), including `ode::sigma_ms2`.
- `engine/src/dash/physics.rs` splits trip energy and fits CdA with dry air at 1010 hPa and 287.05 J/kg·K.
- `engine/src/weather.rs` stores moist-air density on the weather cache.
- `counterfactual::rho_of` scales the champion air density by an ISA temperature ratio.

Those density models are separate. A Rust mirror of the aero, thermal, and power gates is not in the repo.
