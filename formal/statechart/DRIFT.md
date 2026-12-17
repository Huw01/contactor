# Statechart drift against `ActiveEpisode::step`

Checked against `engine/src/domain.rs` `ActiveEpisode::step`. The model was updated where it disagreed with the reducer. The breakaway close is now an effect, described under the finding below.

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

The charge episode is gone from the active state. `DriverStartsDriving` in the model already clears `chargeCtx` in that same step, which is the close. The reducer now emits `CloseCharge` before `OpenTrip`, with `end_ts` equal to the drive-away timestamp. `episodes_since` in `engine/src/dash/live.rs` already ends a charge when the next gear sample is D or R, so the dashboard session end and energy are taken from SQLite samples, not from this effect. The effect is stored as an `events` row of kind `charge_close` and the read path is unchanged, so a charge that ends with Charge End keeps its reported numbers.

## Liveness

`BufferedEventuallyReplayed`, defined as `(conn = "Connected" /\ buffered) ~> ~buffered`, does not hold under `WF_vars(ReplayBufferedFrames)`. TLC explored 1227 states generated and 312 distinct, then reported a cycle. One lap, with `buffered` staying true the whole way:

1. `ChargingStarts` while connected (parked episode becomes a charge).
2. `TakeSnapshot`.
3. `ChargingEnds`.
4. `CacheWeather`.
5. `DriverStartsDriving`.
6. `LinkDrops` (link down; replay is disabled).
7. `LinkComes` (link up again; `buffered` is still true, so replay is enabled).
8. `DriverParks`.
9. `SeeLocation`.
10. Back to `ChargingStarts`.

`ReplayBufferedFrames` is enabled on the connected steps and disabled by `LinkDrops`, so it is not continuously enabled. Weak fairness does not force it. Strong fairness would, because the action is enabled infinitely often on this cycle. It was not added. The engine stores a resend and does not apply it on the live path (`handle_in_tx` returns before `process` when `IsResend` is set), and `replay_db` is an operator action, not something the link being up guarantees. Nothing in the product says buffered frames are eventually replayed whenever the car is connected.

## Numbers on this branch

| spec | distinct | generated | depth |
| --- | --- | --- | --- |
| statechart | 312 | 1227 | 16 |
| precharge | 26429 | 131904 | 31 |
| pitot | 3204 | 20515 | 21 |
| brake | 1153 | 2305 | 2 |

`replayed` records that `ReplayBufferedFrames` has happened, so the statechart, precharge, and pitot counts are about double the previous run. Brake was not given that variable.
