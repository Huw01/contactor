# contactor-physics

One Rust crate for the champion longitudinal model. Native tests and `wasm32-unknown-unknown` (wasm-bindgen) build the same functions. The replay page at `/replay` reads a flat frame buffer from that module. The page does not reimplement the ODE, the grade smoother, the thermal step, the brake classifier, or the privacy strip.

## What is pinned

| Quantity | Value | Role |
|---|---|---|
| Dash scale `k` | 1.029 | `v_true = v_dash / k`; aero scales by `k^2`, aero power by `k^3` |
| `C_fast`, `C_slow` | 391.9 and 87.1 kJ/K | two-node pack; sum 479.0 |
| Pooled RMSE | 0.2164 m/s^2 | published arena result, 0 fitted parameters of 43 |
| Curb mass | 1992 kg | Juniper premium AWD |
| `Cd`, `CdA` | 0.22, 0.57 m^2 | published coefficient and the silhouette estimate |
| `Crr`, `gamma`, `eta` | 0.0095, 0.04, 0.90 | rolling prior already used by the engine, rotational allowance, drivetrain prior |
| Speed gate | 40 m/s true | files faster than this are refused |

`champion_graft.py` is the scoring graft: forward RK4, RTS grade in place of a fixed window, and the sigma swap

`s^2 = max(s_base^2 - (f g σ_glo30)^2, 0) + (f g σ_rts)^2 + s_lat^2 + s_aux^2`

with `f = k / (1 + γ)`. `parity.py` checks the same closed forms the Rust tests check.

## Privacy

`RawLatLon` is crate-private. Its constructor is not exported, including from wasm. A track is converted to local east/north metres and the first and last 500 m are dropped before any frame is returned. Summaries carry no latitude, longitude, VIN, or name. The speed gate rejects anything above ordinary highway speed.

## Replay JSON

`samples[]` with `t_s`, `v_dash_ms`, `p_wheel_w`, and either `x_m`/`y_m` or `lat`/`lon`. Optional: `brake`, `accel`, `ap` (`off`/`on`/`unknown`), `z_m`, `grade_pct`, `current_a`. The wasm export is `replay(json) -> { frames(), summary() }`. `summary.fields` names each column of the frame buffer. The frame buffer ends with `rotor_front_dt_c` and `rotor_rear_dt_c`, the cast-iron surface temperature rise of one front and one rear disc. Friction heat is split 70/30 by axle, 90% into the disc, then through a two-node skin and bulk with speed-dependent convection. Disc geometry is the published Model Y size: 355×28 mm front, 335×20 mm rear, vent fill 0.70, gray-iron 7150 kg/m³ and 500 J/kg·K.

`summary.counterfactuals` carries three open-loop trajectories sampled on the same local-metre spline: `regen-only` (no friction force), `cold-road` (friction capped at μ = 0.35), and `speed-capped` (arc length at most 25 m/s, a 90 km/h statutory cap). After the pedal releases, each run keeps that last braking demand until the speed falls through 0.4 m/s, so a following creep does not turn the stop into a coast. `stop_m` and `delta_m` are metres along that spline. `ribbon_*_m` is the stopping-distance delta drawn at 1 m steps. The replay page does not recompute those integrals. `dashboard/replay/legal-speed.json` is the synthetic drive from `legal_drive_json()`. Dash speed peaks at 94 km/h, under the 95 km/h public cap and under the 40 m/s gate. The trace is local metres, with no latitude or longitude.

## Build

```bash
cd physics/kernel && cargo test --release --locked
make kernel
```

`make kernel` refreshes `dashboard/replay/contactor_physics.js` and `contactor_physics_bg.wasm`.
