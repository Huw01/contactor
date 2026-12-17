---
name: verify-formal
description: Recheck Contactor's episode reducer, the Tesla statechart and its HV and pitot layers, brake bookkeeping, charge and energy guards, the 500 m end strip, and the Lean longitudinal proofs. Use when editing ActiveEpisode::step, charge or energy guards, track stripping, formal/statechart, formal/layers, physics/pitot, formal/brake-economics, or formal/physics/ContactorPhysics.lean.
---

# Verify Contactor formally

A passing check covers the model or the bound named below, not the whole car. Do not weaken a property or a model to make a check pass. If the current code breaks a property, report the counterexample in the code's words and stop.

Move the sync commit forward only after you have confirmed that every check you touched still describes the code at the new commit.

sync: d830392dd1348e7592fa3378d45f9899ffae989e

Read every TLA+ result with the pstack `/statechart` skill. Refer to it by name. Do not copy its commands into this skill or into scripts.

## What each check covers

| Check | Code | Command |
| --- | --- | --- |
| Episode reducer | `engine/src/domain.rs` `ActiveEpisode::step` | `cd engine && cargo test --locked --test episode_model` |
| Charge open/close | `engine/src/charge.rs` `detailed_charge_open`, `detailed_charge_close`, `frame_power_open`, and `ChargeEvent::parse` | `cd engine && cargo test --locked --test charge_props` |
| Energy guards | `engine/src/energy.rs` `with_guards`, `confidence`, `resolve`, `relative_divergence` | `cd engine && cargo test --locked --test energy_props` |
| End strip | `physics/kernel/src/privacy.rs` `strip_local`, `physics/kernel/src/replay.rs` `keep_index` via `end_strip_indices`, `engine/src/dash/lab.rs` `kept_track` | `cd engine && cargo test --locked --test strip_props` |
| Public fixtures | `scripts/check-public-fixtures.py` | `python3 scripts/check-public-fixtures.py` |
| Statechart, precharge, pitot, brake | `formal/statechart/TeslaMetagraph.tla`, `formal/layers/contactor-precharge/HvContactorPrecharge.tla`, `physics/pitot/PitotPhysics.tla`, `formal/brake-economics/BrakeEconomics.tla` | `scripts/verify-tla.sh --full` |
| Lean proofs | `formal/physics/ContactorPhysics.lean` | `scripts/verify-lean.sh` |
| All of the above | the gates list in `scripts/gates.sh` | `scripts/gates.sh --public-only` |

`scripts/verify-tla.sh` exits 2 when Java or `tla2tools.jar` is missing. `scripts/verify-lean.sh` exits 2 when `lake` or `lean` is missing. Both are failures of the toolchain, not of the property.

## Episode reducer

`engine/tests/episode_model.rs` takes the step function as a parameter and walks every sequence of gear D/R/P/N, charge Charging, the four charge-end variants, and Other, of length 1 through 6, starting from `ActiveEpisode::None`. That is 1,111,110 sequences and the four shapes None, Park, Park plus a charge, and Driving.

It checks: a trip does not overlap a charge; `OpenTrip` is emitted exactly when the state enters Driving; `CloseCharge` exactly when `Parked` with a charge becomes Driving, and it is before `OpenTrip`, with `end_ts` equal to that step; `CloseTrip` exactly when Driving becomes Parked; `BindContext(k)` once per newly opened episode `k` and never for an episode that stays open; repeating an event does not change the state or emit Open, Close, or Bind (an `Ignored` log may repeat); Neutral changes nothing; Charging while Driving does not open a charge; Charge End closes only the charge and keeps the park episode. `drop_close_charge` is the mutant that drops `CloseCharge`.

The same file has mutant wrappers. Each named test asserts that its property fails on that wrapper. A change that makes a wrapper pass has deleted the proof that the check can fail.

## Charge, energy, strip, fixtures

Charge: for every `DetailedChargeState` stem in the test, with and without the prefix, plus seeded garbage, open and close are mutually exclusive and agree with `ChargeEvent::parse`. `frame_power_open` is true only for a finite power greater than zero. `open_also_closes` and `zero_counts_as_open` are the mutants.

Energy: `with_guards` clears a non-finite value or a value whose absolute value is above the cap and sets `out_of_range`; `confidence` is none, low, or high from `CONFIDENT_KWH` and `incomplete`; `resolve` picks EnergyRemaining, then LifetimeEnergyUsed, then PackIntegral; divergence is reported only above `DIVERGENCE_THRESHOLD` after `relative_divergence` applies `NOISE_FLOOR_KWH`. Do not change those constants. The mutant tests are `guards_fail_when_non_finite_is_kept`, `confidence_fails_when_incomplete_is_ignored`, `resolve_fails_when_integral_outranks_remaining`, `divergence_fails_when_it_is_dropped`, and `relative_divergence_fails_when_the_floor_is_ignored`.

Strip: seeded polylines and meridian tracks. A kept point is at least 500 m from both ends by path length. Tracks shorter than 1000 m yield nothing. `strip_local` rebases the kept polyline to start at (0, 0). `end_strip_indices` and `kept_track` keep the same indices. `kept_track` returns the original latitude and longitude, not a rebased local frame. The three copies are intentional; do not dedupe them in this check. `strip_window_fails_when_the_start_is_kept` is the mutant.

`scripts/check-public-fixtures.py` is already a gate. Its self-check plants a lat/lon document and a sample over 100 km/h and requires both to fail.

## TLA+

Mutants are `spec.patch` files applied to the clean spec at run time, with an `EXPECT` file whose lines are `INVARIANT Name` or `PROPERTY Name`. The runner checks TLC names that property, not merely that some invariant or a deadlock failed. Witness configs name the invariant that must be violated because the branch was reached. A patch that does not apply, or a name that is not defined in the clean spec, fails `scripts/lints/formal_js.sh`.

Statechart bounds after the reducer alignment: 312 distinct states, 1227 generated, depth 16. Precharge: 26429 distinct, 131904 generated, depth 31. Pitot: 3204 distinct, 20515 generated, depth 21. Brake: 1153 distinct, 2305 generated, depth 2. Brake was not given the `replayed` flag; the other three roughly doubled when that flag was added so a replay witness could name a state.

`NoSleepWithBuffer` is `phase = "Asleep" => ~buffered`. The mutant is `formal/statechart/mutant/sleep-with-buffer`. `EpisodeCtxPairing`, `EpisodeMatchesPhase`, `ContactorMatchesPhase`, and `BoundIsTerminal` have their own mutants. Witnesses: `NeverLinkDrop`, `NeverReplayed`, `NeverCharge`, `NeverTrip`, `NeverBound`, `NeverSlept`.

`ColdStartTrip` is only in the base `Next`. Precharge and pitot do not take it. Closing the contactors from Waking without precharge would set `hvBad.directClose`.

Buffered frames are not eventually replayed while the link is up. Under weak fairness of `ReplayBufferedFrames`, TLC finds a cycle that drops and restores the link and keeps `buffered` true through charge, snapshot, drive, and park. Do not add that liveness property to the clean config.

Model versus reducer, and the charge-drop finding, are in `formal/statechart/DRIFT.md`.

## Lean

`formal/physics` is a Lake package on `leanprover/lean4:v4.36.0` with Mathlib tag `v4.36.0`. `scripts/verify-lean.sh` runs `lake exe cache get`, then `lake env lean ContactorPhysics.lean`, then prints axioms for every theorem. Privacy theorems are `ContactorPhysics.Privacy.*`. The run must show 42 theorems, no `sorry`, and no axiom outside `propext`, `Classical.choice`, and `Quot.sound`. `ContactorPhysics.Privacy.external_payload_only_coarse` uses none; the other 41 use exactly those three. `.lake` is about 7.4 GB and is gitignored. CI caches it on the manifest.

## A real bug or a modeling error

Replay the counterexample on `ActiveEpisode::step` or on the named Rust function, one model step per action. If a step cannot happen in that function, the model is wrong: fix the model, do not delete the property. If every step can happen, the code breaks the property. Say the sequence in the code's event names and the harm in one sentence. `formal/statechart/DRIFT.md` records one such finding: from None, Charging, then gear D, the charge episode disappears and the effects are only `OpenTrip` and `BindContext(Trip)`.

## After a change

If you changed a covered function, re-run the command in the table before moving the sync commit. If you changed a state machine, re-run `scripts/verify-tla.sh --full` and read the result with `/statechart`. Update `EXPECT` and `spec.patch` when the clean spec moves; do not commit a fresh copy of the spec under `mutant/`.
