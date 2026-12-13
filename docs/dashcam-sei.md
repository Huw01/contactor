# Dashcam SEI and critical segments

`engine/src/dashcam_sei.rs` decodes Tesla `SeiMetadata` frames (the protobuf carried in dashcam H.264 SEI, about 30-36 Hz). `engine/src/critical_events.rs` flags short windows in that stream or in SQLite `samples`. Both are pure filters over a sample sequence: unit tests cover them. They are not a concurrency protocol, so they do not add a TLA+ model.

## Wire format

Protobuf wire types, field numbers 1 through 16. Unknown fields are skipped. Absolute coordinates are read only long enough to turn the batch into a local displacement, then dropped. `encode` never writes fields 11 or 12. JSONL never contains `lat`, `lon`, `latitude`, `longitude`, `gps`, or `vin`.

| # | Field | Wire | JSON |
|---|---|---|---|
| 1 | `version` | uint32 | `version` |
| 2 | `gear_state` | enum | `park` `drive` `reverse` `neutral` |
| 3 | `frame_seq_no` | uint64 | `frame_seq_no` |
| 4 | `vehicle_speed_mps` | float | m/s |
| 5 | `accelerator_pedal_position` | float | fraction or percent, as on the wire |
| 6 | `steering_wheel_angle` | float | as on the wire |
| 7 | `blinker_on_left` | bool | |
| 8 | `blinker_on_right` | bool | |
| 9 | `brake_applied` | bool | |
| 10 | `autopilot_state` | enum | `none` `self_driving` `autosteer` `tacc` |
| 11 | `latitude_deg` | double | discarded |
| 12 | `longitude_deg` | double | discarded |
| 13 | `heading_deg` | double | degrees, 0.1 |
| 14 | `linear_acceleration_mps2_x` | double | longitudinal, negative is braking |
| 15 | `linear_acceleration_mps2_y` | double | |
| 16 | `linear_acceleration_mps2_z` | double | |

Gear values: 0 park, 1 drive, 2 reverse, 3 neutral. Autopilot values: 0 none, 1 self-driving, 2 autosteer, 3 TACC. Any other positive autopilot code counts as engaged so a newer assist state is not treated as already off.

An Annex-B or length-prefixed NAL whose type is 6 is unwrapped as SEI. Payload type 5 (`user_data_unregistered`) drops the 16-byte UUID and decodes the rest. Emulation-prevention bytes (`00 00 03`) are removed first.

`import_jsonl` / `export_jsonl` are one JSON object per line. `apply_relative_displacement` sets `east_m` and `north_m` from the first plausible fix in the batch (Earth radius 6,371,000 m, local tangent plane, rounded to 0.01 m) and then clears the fix. `step_east_m` / `step_north_m` are the delta from the previous fix. The origin itself is not kept.

Missing timestamps are filled with `stamp_missing` only when the caller passes a rate inside 30 to 36 Hz (nominal 36). A measured rate is in band from 29.5 to 36.5 Hz.

## Critical windows

`contactor critical-segments --db PATH` reads SQLite read-only. `--jsonl PATH` reads a frame file. `GET /api/critical-segments` uses the live database; replay mode returns an empty list. The response is `#/$defs/critical_segments` in `dashboard/api/schema.json`. The vehicle is `vk` plus 12 hex digits from the salt, never the VIN.

Defaults:

| Threshold | Value | Trigger |
|---|---|---|
| `hard_decel_mps2` | -3.5 | longitudinal `a` strictly below this |
| `friction_energy_j` | 40,000 | integrated friction over 4 s |
| `pack_current_abs_a` | 400 | absolute pack current, and the bus is closed when voltage is known |
| `voltage_sag_v` | 20 | drop from the previous 10 s closed-bus peak, with at least 50 A of load |
| `disengage_min_speed_mps` | 1 | autopilot events below this speed are ignored |

Windows pad 2 s before and 3 s after each trigger, and triggers within 1 s of each other merge. Bounds are clipped to the samples that exist.

Friction energy is a kinematic estimate, not the `BrakeEconomics` residual (that residual needs regen, aero, roll, and grade). While the brake is applied and longitudinal acceleration is negative:

`mass * max(0, -ax - regen_cap) * speed * dt`

Default mass is 2,100 kg and `regen_cap` is 2.5 m/s^2. Both are estimator constants (`--mass`, `--regen-cap` on the CLI). Pack power, when voltage and current exist and the bus is at least 200 V, is `|V * I|`. Otherwise peak power is the mechanical braking power `mass * (-ax) * speed`.

`VehicleSpeed` in SQLite is miles per hour, matching the rest of the engine (`* 1.609344 / 3.6` to m/s). `LongitudinalAcceleration`, `LinearAccelerationX`, and `AccelLong` are m/s^2. If none of those is present, acceleration is inferred from speed only when the step is between 0.2 s and 2 s, so a 30-36 Hz speed channel is not differentiated into noise. `PackCurrent` negative is discharge. Voltage under 200 V is an open bus and is not a sag and not the reported minimum.

Autopilot disengagement is engaged to not-engaged while moving. Intervention is the brake or accelerator while assist is on, or self-driving dropping to autosteer or TACC.

Severity is 0 to 100: up to 40 for how far past -3.5 m/s^2 the peak is, up to 30 for friction energy above the threshold, up to 15 for pack current, 12 for a sag, 25 for a disengagement, 20 for an intervention.

Fixtures in the tests are synthetic and stay at legal road speed (at most 22 m/s in the checked cases). No personal coordinates or VINs.
