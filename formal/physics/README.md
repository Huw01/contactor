# ContactorPhysics.lean

Lean 4 development of the champion longitudinal model (TL-43). The file is `ContactorPhysics.lean`: force balance, dash-speed `k^2` / `k^3` inflation, quadrature and inverse-variance grade fusion, the two-node pack (`391.9 + 87.1 = 479.0` kJ/K), and a type-level privacy boundary whose raw position constructor is private.

The checked development is 42 theorems, 0 `sorry`, 0 custom axioms, on Lean 4.36 with Mathlib. Only the standard axioms `propext`, `Classical.choice`, and `Quot.sound` appear. This repository does not run `lake`; the executable counterpart is `physics/kernel`, and the brake bookkeeping state machine is `formal/brake-economics`.
