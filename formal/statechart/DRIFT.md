# Statechart drift against `ActiveEpisode::step`

Checked against `engine/src/domain.rs` `ActiveEpisode::step` at the commit this branch is based on. The model was updated where it disagreed with the reducer. Product code was left as it is.

## Brought into the model

`DriverStartsDriving` now allows `phase \in {"Parked", "Charging"}`. The reducer opens a trip from `Parked { charge: Some(_) }` on gear D or R in one step and drops the charge. The old model required `ChargingEnds` first.

`ColdStartTrip` opens a trip from `Waking` with `episode = "None"` and the link up, and closes the contactors in that step. The reducer opens a trip from `ActiveEpisode::None` on gear D or R with no parked episode first. `Waking` plus `episode = "None"` is the model state that still has no episode. The precharge and pitot specs do not include this action: a contactor close from `Waking` without precharge would set `hvBad.directClose` and break `CloseOnlyAfterPrecharge`.

`RepeatedChargeFrame` is an explicit no-op while `phase = "Charging"`. The reducer keeps `Parked { charge: Some(_) }` when `Charging` repeats.

`NoSleepWithBuffer` is `phase = "Asleep" => ~buffered`. `CarFallsAsleep` already required `~buffered`; nothing checked the resulting state. The mutant `sleep-with-buffer` removes that guard.

`EpisodeCtxPairing` names the ctx/episode conjuncts that also sit inside `TypeOK`. The mutant `ctx-pairing` opens a park episode and leaves `ctx = "None"`.

Charge End while `Driving` was already a no-op (`ChargeFrameWhileNotParked`). Neutral was already a no-op. Those match the reducer.

## Finding in the reducer

Sequence, from `ActiveEpisode::None`, vehicle key `vkTEST`:

1. `Event::Charge(ChargeEvent::Charging)` at ts 100 yields `Parked { park, charge: Some(_) }` and `[BindContext(Park), BindContext(Charge)]`.
2. `Event::Gear(Gear::Drive)` yields `Driving { trip }` and `[OpenTrip, BindContext(Trip)]`.

The charge episode is gone. No effect records that the charge closed. `Effect` has no charge-close variant, and `Charge End` while parked also returns an empty effect list, so this matches the existing charge-end shape. The test `drive_while_parked_and_charging_opens_a_trip` locks the sequence in. The in-memory charge disappears without an end marker. Charge history shown by the dashboard is derived from stored samples, not from this effect list.

## Liveness

`BufferedEventuallyReplayed`, defined as `(conn = "Connected" /\ buffered) ~> ~buffered`, does not hold under `WF_vars(ReplayBufferedFrames)`. TLC finds a cycle (1227 states generated, 312 distinct) that returns to a connected, buffered charging state. The link drops and comes back while `buffered` stays true, and the car charges, snapshots, drives, and parks without taking `ReplayBufferedFrames`. Replay is not continuously enabled, because `LinkDrops` disables it, so weak fairness does not force the replay. The property was not added to `TeslaMetagraph.cfg`.

## Numbers on this branch

| spec | distinct | generated | depth |
| --- | --- | --- | --- |
| statechart | 312 | 1227 | 16 |
| precharge | 26429 | 131904 | (clean run, 0 violations) |
| pitot | 3204 | 20515 | (clean run, 0 violations) |
| brake | 1153 | 2305 | (unchanged spec) |

`replayed` records that `ReplayBufferedFrames` has happened, so the statechart, precharge, and pitot counts are about double the previous run. Brake was not given that variable.
