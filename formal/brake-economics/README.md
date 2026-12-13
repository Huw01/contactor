# Brake economics

`BrakeEconomics.tla` is the friction-versus-regen bookkeeping model. TLC checks the clean spec, nine mutants, and six reachability witnesses (`scripts/verify-tla.sh --only brake`, and `--full` with the rest of the suite).

The Rust classifier in `physics/kernel` uses the same residual:

`ke + trac - regen - aero - roll - grade`

A counted friction event is a blended brake above one sigma, or an intervention brake above two sigma when the assist state is on. Sub-sigma presses are not billed. Cost is cumulative waste times the rate, and both totals are monotonic.

The published large-state run (21M+ states, 0 errors) used a wider constant set. The constants in `BrakeEconomics.cfg` are the CI model: deadlock checking stays on, and every mutant is small enough to finish inside the gate. The proof obligations are the same nine invariants plus `MonotonicCumulativeCost`.
