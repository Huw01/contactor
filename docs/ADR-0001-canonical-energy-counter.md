# ADR-0001: One canonical trip energy counter, and a flag when the others disagree

Status: accepted. Applies to every `Trip` node and every `physics_trips` entry.

## Context

The first logged drive (5.46 mi, 8.79 km, cold LFP pack, about 5 C) produced three honest trip-energy numbers that disagreed:

| Counter | Signal | Drive 1 | Resolution / failure mode |
|---|---|---|---|
| BMS energy delta | `EnergyRemaining`, start minus end | **2.12 kWh** (2.00 kWh from the first sample after wake) | 0.02 kWh steps. Includes propulsion, HVAC, auxiliaries and cold-pack losses. |
| Lifetime meter delta | `LifetimeEnergyUsed`, end minus start | 2.672 kWh (259.912 to 262.584) | About 0.5 kWh steps, so a short trip can be off by 25 % from rounding alone. |
| Integrated pack power | `-PackVoltage x PackCurrent` over time | 1.26 to 1.44 kWh | Samples about 5 s apart with 37 to 67 s stop gaps. Misses transients and the energy inside gaps, so it is a lower bound. |

Pairwise spread on Drive 1: about 21 % (BMS vs lifetime), 36 % (BMS vs integral), 49 % (lifetime vs integral).

## Decision

1. **Canonical counter: BMS `EnergyRemaining` delta.** It has the finest continuous resolution of the three, measures what the pack actually lost (the quantity range and Wh/km are about), and does not depend on sampling cadence.
2. **Fallback order, always tagged:** `EnergyRemaining`, then `LifetimeEnergyUsed`, then the pack-power integral. Every trip carries `energy_source` and `energy_canonical` (true only for `EnergyRemaining`). A consumer can never see a number without knowing which counter produced it. Implemented once, in `engine/src/energy.rs` (`EnergySource::PRIORITY`, `resolve`). No other code picks a counter.
3. **Divergence flag.** When at least two counters are present and `|a - b| / max(|a|, |b|) > 0.25` for any pair whose larger value is at least 0.25 kWh, the trip carries `energy_counter_divergence` with `max_pct`, `threshold_pct` (25), the lowest and highest counter, and the canonical source. The raw readings are always in `energy_counters_kwh`. A pair at exactly 25 % is not flagged. Below 0.25 kWh the ratio is noise (parked ticks, 0.02 kWh steps) and is ignored.
4. **`PackCurrent` sign is measured, not assumed:** negative is discharge (down to -659.1 A at full pedal), positive is regen (up to +85.9 A). `energy::pack_power_w(v, i)` is `-v * i`, so discharge power is positive everywhere downstream. The dashboard `current_sign` field is `negative_discharge_verified`.

## Consequences

- Drive 1 reports 2.12 kWh and about 241 Wh/km with `energy_counter_divergence.max_pct` near 49, instead of silently showing whichever counter a code path happened to use.
- When the source is `EnergyRemaining`, the API field `energy_resolution_kwh` is `ER_RESOLUTION_KWH` (0.25). That is the published resolution, separate from the 0.02 kWh step size in the Drive 1 context above. Divergence still uses the 0.25 ratio and the 0.25 kWh floor. A common window shorter than 60 s drops the divergence flag. `energy_incomplete` is set when no `EnergyRemaining` sample lands within 600 s after Park. Confidence is `high`, `low`, or `none`. `low` is a value under 1.0 kWh, or any value when the window is incomplete.
- Before this change the live physics trip reported the pack-power integral as `energy_used_kwh` and guessed the current sign from the energy drop. Both are gone.
- The integral only pairs a current sample with a voltage sample at most 10 s older, and skips gaps longer than 30 s, so it never invents energy across a stop.
- Adding a fourth counter means adding one `EnergySource` variant and one `EnergyReadings` field. The schema, the lint and the tests then force it to be tagged.

## Enforced by

- `engine/src/energy.rs` unit tests: Drive 1 numbers (2.12 / 2.67 / 1.35 flags, keeps `EnergyRemaining`), concordant 5.0 / 5.2 does not flag, exactly 25 % does not flag, noise floor, fallback tagging, sign convention, integral gaps and regen.
- `engine/tests/energy.rs`: the same cases through `Engine` into SQLite, then the dashboard physics trip that `contactor serve` rebuilds.
- `scripts/lints/invariants.py` (`make lint`): pins the 0.25 threshold, the 0.25 kWh floor, the sign constant, the canonical counter and the fallback order, forbids silent `.or(...)` counter fallbacks and any `positive_discharge_assumed` in the engine, and requires every API object carrying `energy_used_kwh` to also carry its source tag and divergence flag in `dashboard/api/schema.json`.
