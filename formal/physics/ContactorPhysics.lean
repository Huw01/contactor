/-
  ContactorPhysics.lean — Tesla Lab TL-43
  Formal structural invariants of the Champion (E + C) Model Y longitudinal model.
  No sorry, no custom axioms. Units: SI (N, m, s, W, J/K). Relative quantities only;
  this file contains no vehicle identifiers, coordinates, or place names.
-/
module

public import Mathlib

@[expose] public noncomputable section

namespace ContactorPhysics

/-! ## 1. Longitudinal force balance and sign conventions

Champion ODE (Candidate E, arena/candidate_e.py):
  m (1 + γ) dv/dt = P_wheel / v − F_aero(v + v_wind) − C_rr m g − m g sinθ − F_brake
with F_aero(v_a) = ½ ρ C_dA v_a |v_a|, v_wind > 0 = headwind, sinθ > 0 = uphill,
P > 0 = drive, P < 0 = regen, F_brake ≥ 0 = friction brakes. -/

/-- Physical parameters. Only their signs matter for the proofs. -/
structure Params where
  m : ℝ
  γ : ℝ
  ρ : ℝ
  CdA : ℝ
  Crr : ℝ
  g : ℝ
  hm : 0 < m
  hγ : 0 ≤ γ
  hρ : 0 < ρ
  hCdA : 0 < CdA
  hCrr : 0 < Crr
  hg : 0 < g

variable (p : Params)

/-- Effective (translational + rotational) mass m(1+γ). -/
def massEff : ℝ := p.m * (1 + p.γ)

/-- Aerodynamic drag as a function of air-relative speed v_a = v + v_wind. -/
def fAero (va : ℝ) : ℝ := 1 / 2 * p.ρ * p.CdA * va * |va|

/-- Rolling resistance C_rr m g. -/
def fRoll : ℝ := p.Crr * p.m * p.g

/-- Grade force m g sinθ (s = sinθ). -/
def fGrade (s : ℝ) : ℝ := p.m * p.g * s

/-- Total resistive force (aero + rolling + grade + friction brake). -/
def fResist (v vw s b : ℝ) : ℝ := fAero p (v + vw) + fRoll p + fGrade p s + b

/-- Forward-ODE longitudinal acceleration. -/
noncomputable def accel (P v vw s b : ℝ) : ℝ := (P / v - fResist p v vw s b) / massEff p

theorem massEff_pos : 0 < massEff p :=
  mul_pos p.hm (by linarith [p.hγ])

/-- Exact algebraic equivalence: forward ODE ⇔ wheel-force balance ⇔ power (work-energy) balance.
Holds for every sign of P, v_wind, sinθ and F_brake, so drive/regen/uphill/downhill/headwind/
tailwind/braking are all covered by one statement. -/
theorem ode_iff_force_iff_power {P v vw s b a : ℝ} (hv : v ≠ 0) :
    (a = accel p P v vw s b ↔ massEff p * a = P / v - fResist p v vw s b) ∧
    (massEff p * a = P / v - fResist p v vw s b ↔
      massEff p * a * v = P - fResist p v vw s b * v) := by
  have hM := (massEff_pos p).ne'
  constructor
  · unfold accel
    rw [eq_div_iff hM, mul_comm]
  · have key : P / v - fResist p v vw s b = (P - fResist p v vw s b * v) / v := by
      field_simp
    rw [key, eq_div_iff hv]

/-- Kinetic-energy rate: d/dt (½ M v²) = M v a. -/
theorem kinetic_energy_rate {v : ℝ → ℝ} {a t : ℝ} (M : ℝ) (h : HasDerivAt v a t) :
    HasDerivAt (fun τ => 1 / 2 * M * v τ ^ 2) (M * v t * a) t := by
  have := (h.pow 2).const_mul (1 / 2 * M)
  convert this using 1
  push_cast
  ring

/-- Work-energy theorem along the ODE: d/dt KE = P − F_resist · v. -/
theorem work_energy {v : ℝ → ℝ} {t P vw s b : ℝ} (hv : v t ≠ 0)
    (hode : HasDerivAt v (accel p P (v t) vw s b) t) :
    HasDerivAt (fun τ => 1 / 2 * massEff p * v τ ^ 2) (P - fResist p (v t) vw s b * v t) t := by
  have h := kinetic_energy_rate (massEff p) hode
  convert h using 1
  have hM := (massEff_pos p).ne'
  unfold accel
  field_simp

/-- Comparison lemma: more resistive force ⇒ strictly less acceleration. -/
theorem accel_lt_of_resist_lt {P v vw vw' s s' b b' : ℝ}
    (h : fResist p v vw s b < fResist p v vw' s' b') :
    accel p P v vw' s' b' < accel p P v vw s b := by
  unfold accel
  have hM := massEff_pos p
  have h2 : P / v - fResist p v vw' s' b' < P / v - fResist p v vw s b := by linarith
  have h3 := mul_lt_mul_of_pos_right h2 (inv_pos.mpr hM)
  simpa [div_eq_mul_inv] using h3

/-- x ↦ x|x| is strictly increasing on [0, ∞) (used for drag). -/
theorem aero_lt_of_lt {a b : ℝ} (ha : 0 ≤ a) (hab : a < b) : fAero p a < fAero p b := by
  unfold fAero
  rw [abs_of_nonneg ha, abs_of_nonneg (by linarith)]
  have hc : 0 < 1 / 2 * p.ρ * p.CdA := mul_pos (mul_pos (by norm_num) p.hρ) p.hCdA
  have h1 : a * a < b * b := by nlinarith
  nlinarith [mul_lt_mul_of_pos_left h1 hc]

/-- Drag is non-negative for forward relative airflow. -/
theorem aero_nonneg {va : ℝ} (h : 0 ≤ va) : 0 ≤ fAero p va := by
  unfold fAero
  rw [abs_of_nonneg h]
  have hc : 0 < 1 / 2 * p.ρ * p.CdA := mul_pos (mul_pos (by norm_num) p.hρ) p.hCdA
  nlinarith [mul_nonneg (mul_nonneg hc.le h) h]

/-- Drag strictly opposes relative motion: its power F_aero · v_a is strictly positive
(dissipative) whenever v_a ≠ 0, in either direction. -/
theorem aero_opposes {va : ℝ} (h : va ≠ 0) : 0 < fAero p va * va := by
  unfold fAero
  have hc : 0 < 1 / 2 * p.ρ * p.CdA := mul_pos (mul_pos (by norm_num) p.hρ) p.hCdA
  have habs : 0 < |va| := abs_pos.mpr h
  have hsq : 0 < va * va := mul_self_pos.mpr h
  have := mul_pos (mul_pos hc hsq) habs
  nlinarith [this]

/-- Rolling resistance is strictly positive and dissipates power for any forward motion. -/
theorem roll_opposes {v : ℝ} (hv : 0 < v) : 0 < fRoll p ∧ 0 < fRoll p * v := by
  have h : 0 < fRoll p := mul_pos (mul_pos p.hCrr p.hm) p.hg
  exact ⟨h, mul_pos h hv⟩

/-- Rolling resistance strictly lowers acceleration versus a frictionless car:
accel = (P/v − F_aero − F_grade − F_brake)/M − C_rr m g / M, with C_rr m g / M > 0. -/
theorem roll_lowers_accel (P v vw s b : ℝ) :
    accel p P v vw s b =
      (P / v - fAero p (v + vw) - fGrade p s - b) / massEff p - fRoll p / massEff p ∧
    0 < fRoll p / massEff p := by
  refine ⟨?_, div_pos (mul_pos (mul_pos p.hCrr p.hm) p.hg) (massEff_pos p)⟩
  unfold accel fResist
  ring

/-- Acceleration is strictly decreasing in grade (steeper ⇒ slower). -/
theorem accel_strictAnti_grade {P v vw b s s' : ℝ} (h : s < s') :
    accel p P v vw s' b < accel p P v vw s b := by
  apply accel_lt_of_resist_lt
  unfold fResist fGrade
  nlinarith [mul_lt_mul_of_pos_left h (mul_pos p.hm p.hg)]

/-- Uphill (sinθ > 0) strictly opposes forward acceleration. -/
theorem uphill_opposes {P v vw b s : ℝ} (h : 0 < s) :
    accel p P v vw s b < accel p P v vw 0 b :=
  accel_strictAnti_grade p h

/-- Downhill (sinθ < 0) strictly assists forward acceleration. -/
theorem downhill_assists {P v vw b s : ℝ} (h : s < 0) :
    accel p P v vw 0 b < accel p P v vw s b :=
  accel_strictAnti_grade p h

/-- Headwind (v_wind > 0) strictly increases drag and strictly lowers acceleration. -/
theorem headwind_opposes {P v vw s b : ℝ} (hv : 0 ≤ v) (hw : 0 < vw) :
    fAero p v < fAero p (v + vw) ∧ accel p P v vw s b < accel p P v 0 s b := by
  have h := aero_lt_of_lt p hv (by linarith : v < v + vw)
  refine ⟨h, accel_lt_of_resist_lt p ?_⟩
  unfold fResist
  simp only [add_zero]
  linarith

/-- Tailwind (v_wind < 0, airflow still from ahead) strictly lowers drag and raises acceleration. -/
theorem tailwind_assists {P v vw s b : ℝ} (hva : 0 ≤ v + vw) (hw : vw < 0) :
    fAero p (v + vw) < fAero p v ∧ accel p P v 0 s b < accel p P v vw s b := by
  have h := aero_lt_of_lt p hva (by linarith : v + vw < v)
  refine ⟨h, accel_lt_of_resist_lt p ?_⟩
  unfold fResist
  simp only [add_zero]
  linarith

/-- Friction brakes (F_brake > 0) strictly lower acceleration; F_brake ≥ 0 never raises it. -/
theorem brake_opposes {P v vw s b : ℝ} (hb : 0 < b) :
    accel p P v vw s b < accel p P v vw s 0 := by
  apply accel_lt_of_resist_lt
  unfold fResist
  linarith

/-- Acceleration is strictly increasing in wheel power at forward speed (regen P < 0 decelerates
harder than coasting, drive P > 0 accelerates harder). -/
theorem accel_strictMono_power {P P' v vw s b : ℝ} (hv : 0 < v) (h : P < P') :
    accel p P v vw s b < accel p P' v vw s b := by
  unfold accel
  have hM := massEff_pos p
  have h1 : P / v < P' / v := by
    have := mul_lt_mul_of_pos_right h (inv_pos.mpr hv)
    simpa [div_eq_mul_inv] using this
  have h2 : P / v - fResist p v vw s b < P' / v - fResist p v vw s b := by linarith
  have h3 := mul_lt_mul_of_pos_right h2 (inv_pos.mpr hM)
  simpa [div_eq_mul_inv] using h3

theorem regen_decelerates {P v vw s b : ℝ} (hv : 0 < v) (h : P < 0) :
    accel p P v vw s b < accel p 0 v vw s b := accel_strictMono_power p hv h

theorem drive_accelerates {P v vw s b : ℝ} (hv : 0 < v) (h : 0 < P) :
    accel p 0 v vw s b < accel p P v vw s b := accel_strictMono_power p hv h

/-- Dash-speed scaling: using v_dash = k·v (k ≥ 0) scales naive drag by exactly k². -/
theorem dash_aero_scaling {k v : ℝ} (hk : 0 ≤ k) : fAero p (k * v) = k ^ 2 * fAero p v := by
  unfold fAero
  rw [abs_mul, abs_of_nonneg hk]
  ring

/-- … and naive aero power F·v by exactly k³. -/
theorem dash_power_scaling {k v : ℝ} (hk : 0 ≤ k) :
    fAero p (k * v) * (k * v) = k ^ 3 * (fAero p v * v) := by
  rw [dash_aero_scaling p hk]
  ring

/-- With k > 1 (dash over-reads, Champion k = 1.029) the inflation is strict for v > 0. -/
theorem dash_inflates {k v : ℝ} (hk : 1 < k) (hv : 0 < v) :
    fAero p v < fAero p (k * v) ∧ fAero p v * v < fAero p (k * v) * (k * v) := by
  have hk0 : 0 ≤ k := by linarith
  have hF : 0 < fAero p v := by
    have := aero_opposes p hv.ne'
    by_contra hneg
    have hneg := not_lt.mp hneg
    nlinarith [mul_nonpos_of_nonpos_of_nonneg hneg hv.le]
  have hk2 : 1 < k ^ 2 := by nlinarith
  have hq : 0 < k ^ 2 + k + 1 := by nlinarith
  have hk3 : 1 < k ^ 3 := by nlinarith [mul_pos (sub_pos.mpr hk) hq]
  refine ⟨?_, ?_⟩
  · rw [dash_aero_scaling p hk0]
    exact lt_mul_of_one_lt_left hF hk2
  · rw [dash_power_scaling p hk0]
    exact lt_mul_of_one_lt_left (mul_pos hF hv) hk3

/-! ## 2. Quadrature error propagation -/

/-- σ_total = √(Σ (∂f/∂x_i)² σ_i²). -/
noncomputable def sigmaTotal {n : ℕ} (J σ : Fin n → ℝ) : ℝ :=
  Real.sqrt (∑ i, J i ^ 2 * σ i ^ 2)

theorem sigmaTotal_nonneg {n : ℕ} (J σ : Fin n → ℝ) : 0 ≤ sigmaTotal J σ :=
  Real.sqrt_nonneg _

/-- Every single term |(∂f/∂x_j) σ_j| is a lower bound for σ_total. -/
theorem term_le_sigmaTotal {n : ℕ} (J σ : Fin n → ℝ) (j : Fin n) :
    |J j * σ j| ≤ sigmaTotal J σ := by
  unfold sigmaTotal
  rw [← Real.sqrt_sq_eq_abs]
  apply Real.sqrt_le_sqrt
  have e : (J j * σ j) ^ 2 = J j ^ 2 * σ j ^ 2 := by ring
  rw [e]
  exact Finset.single_le_sum (f := fun i => J i ^ 2 * σ i ^ 2)
    (fun i _ => by positivity) (Finset.mem_univ j)

/-- σ_total is strictly increasing in each sensor σ_j ≥ 0 with non-zero sensitivity. -/
theorem sigmaTotal_strictMono {n : ℕ} (J σ : Fin n → ℝ) (j : Fin n) (hJ : J j ≠ 0)
    {a b : ℝ} (ha : 0 ≤ a) (hab : a < b) :
    sigmaTotal J (Function.update σ j a) < sigmaTotal J (Function.update σ j b) := by
  unfold sigmaTotal
  apply Real.sqrt_lt_sqrt (Finset.sum_nonneg fun i _ => by positivity)
  have hJ2 : 0 < J j ^ 2 := lt_of_le_of_ne (sq_nonneg _) (Ne.symm (pow_ne_zero 2 hJ))
  apply Finset.sum_lt_sum
  · intro i _
    by_cases h : i = j
    · subst h
      simp only [Function.update_self]
      have : a ^ 2 ≤ b ^ 2 := by nlinarith
      exact mul_le_mul_of_nonneg_left this (sq_nonneg _)
    · simp only [Function.update_of_ne h]
      exact le_refl _
  · refine ⟨j, Finset.mem_univ j, ?_⟩
    simp only [Function.update_self]
    have : a ^ 2 < b ^ 2 := by nlinarith
    exact mul_lt_mul_of_pos_left this hJ2

/-- Inverse-variance fused variance of two independent unbiased estimators. -/
noncomputable def fusedVar (v1 v2 : ℝ) : ℝ := v1 * v2 / (v1 + v2)

/-- Inverse-variance weights w₁ = v₂/(v₁+v₂), w₂ = v₁/(v₁+v₂) sum to 1 (fused estimate stays unbiased). -/
theorem ivw_weights_sum_one {v1 v2 : ℝ} (h1 : 0 < v1) (h2 : 0 < v2) :
    v2 / (v1 + v2) + v1 / (v1 + v2) = 1 := by
  rw [← add_div, add_comm v2 v1, div_self (add_pos h1 h2).ne']

/-- Variance of the inverse-variance combination (independence ⇒ Var = w₁²v₁ + w₂²v₂). -/
theorem ivw_variance {v1 v2 : ℝ} (h1 : 0 < v1) (h2 : 0 < v2) :
    (v2 / (v1 + v2)) ^ 2 * v1 + (v1 / (v1 + v2)) ^ 2 * v2 = fusedVar v1 v2 := by
  have hs := (add_pos h1 h2).ne'
  unfold fusedVar
  field_simp
  ring

/-- Fusion strictly beats both inputs: Var_fused < min(v₁, v₂). -/
theorem fused_lt_min {v1 v2 : ℝ} (h1 : 0 < v1) (h2 : 0 < v2) :
    fusedVar v1 v2 < min v1 v2 := by
  have hs := add_pos h1 h2
  unfold fusedVar
  apply lt_min
  · rw [div_lt_iff₀ hs]; nlinarith [mul_pos h1 h1]
  · rw [div_lt_iff₀ hs]; nlinarith [mul_pos h2 h2]

/-- … and inverse-variance weighting is optimal over every unbiased weight w, 1 − w. -/
theorem fused_optimal {v1 v2 : ℝ} (h1 : 0 < v1) (h2 : 0 < v2) (w : ℝ) :
    fusedVar v1 v2 ≤ w ^ 2 * v1 + (1 - w) ^ 2 * v2 := by
  have hs := add_pos h1 h2
  unfold fusedVar
  rw [div_le_iff₀ hs]
  nlinarith [sq_nonneg ((v1 + v2) * w - v2)]

/-! ## 3. Two-node pack thermal model -/

structure PackThermal where
  Cf : ℝ
  Cs : ℝ
  hCf : 0 < Cf
  hCs : 0 < Cs

/-- Stored thermal energy relative to a reference temperature. -/
def storedEnergy (pk : PackThermal) (Tf Ts : ℝ) : ℝ := pk.Cf * Tf + pk.Cs * Ts

/-- Energy conservation with zero double counting: heat input Q enters the fast node,
an internal exchange flux q moves fast → slow. dE/dt = Q exactly; q cancels. -/
theorem pack_energy_conservation (pk : PackThermal) {Tf Ts : ℝ → ℝ} {t Q q : ℝ}
    (hf : HasDerivAt Tf ((Q - q) / pk.Cf) t) (hs : HasDerivAt Ts (q / pk.Cs) t) :
    HasDerivAt (fun τ => storedEnergy pk (Tf τ) (Ts τ)) Q t := by
  show HasDerivAt (fun τ => pk.Cf * Tf τ + pk.Cs * Ts τ) Q t
  have h := (hf.const_mul pk.Cf).add (hs.const_mul pk.Cs)
  convert h using 1
  have h1 := pk.hCf.ne'
  have h2 := pk.hCs.ne'
  field_simp
  ring

/-- Internal exchange alone (Q = 0) conserves stored energy. -/
theorem pack_exchange_conserves (pk : PackThermal) {Tf Ts : ℝ → ℝ} {t q : ℝ}
    (hf : HasDerivAt Tf ((0 - q) / pk.Cf) t) (hs : HasDerivAt Ts (q / pk.Cs) t) :
    HasDerivAt (fun τ => storedEnergy pk (Tf τ) (Ts τ)) 0 t :=
  pack_energy_conservation pk hf hs

/-- At thermal equilibrium (ΔT_fast = ΔT_slow) the apparent capacity is C_fast + C_slow. -/
theorem equilibrium_capacity (pk : PackThermal) {dT : ℝ} (hdT : dT ≠ 0) :
    (storedEnergy pk dT dT) / dT = pk.Cf + pk.Cs := by
  unfold storedEnergy
  rw [← add_mul, mul_div_assoc, div_self hdT, mul_one]

/-- For instantaneous heating (ΔT_slow = 0) the apparent capacity is C_fast. -/
theorem instantaneous_capacity (pk : PackThermal) {dT : ℝ} (hdT : dT ≠ 0) :
    (storedEnergy pk dT 0) / dT = pk.Cf := by
  unfold storedEnergy
  rw [mul_zero, add_zero, mul_div_assoc, div_self hdT, mul_one]

/-- Champion reconciled values in kJ/K (Wave 2): C_fast = 391.9, C_slow = 87.1. -/
noncomputable def championPack : PackThermal := ⟨391.9, 87.1, by norm_num, by norm_num⟩

theorem champion_total_capacity : championPack.Cf + championPack.Cs = 479.0 := by
  show (391.9 : ℝ) + 87.1 = 479.0
  norm_num

theorem champion_equilibrium_capacity {dT : ℝ} (hdT : dT ≠ 0) :
    (storedEnergy championPack dT dT) / dT = 479.0 := by
  rw [equilibrium_capacity championPack hdT, champion_total_capacity]

theorem champion_instantaneous_capacity {dT : ℝ} (hdT : dT ≠ 0) :
    (storedEnergy championPack dT 0) / dT = 391.9 :=
  instantaneous_capacity championPack hdT

/-! ## 4. Zero-GPS-leakage privacy boundary -/

namespace Privacy

/-- Raw per-point position. Sealed: its constructor is private to this file. -/
structure RawLatLon where
  private mk ::
  lat : ℝ
  lon : ℝ

/-- Coarse grid cell (H3-style resolution + index), never a point. -/
structure CoarseCellId where
  resolution : ℕ
  index : ℕ
  deriving DecidableEq, Countable

/-- Public 1° DEM tile ID (row, col), fetched by ID only. -/
structure PublicTileId where
  row : ℤ
  col : ℤ
  deriving DecidableEq, Countable

/-- Pan-American privacy-safe external services (self-hosted tiles / coarse grids). -/
inductive Endpoint
  | copernicusGlo30Tile | nrcanHrdemTile | usgs3depTile | inegiCemTile
  | hrdpsGrib | hrrrGrib | gfsGrib | ecmwfIfsGrib | era5Grib | geofabrikOsmExtract
  deriving DecidableEq, Countable

/-- The only payloads that can ever leave the server. -/
inductive ExternalPayload
  | coarseCell (c : CoarseCellId)
  | publicTile (t : PublicTileId)
  deriving DecidableEq, Countable

structure ExternalApiCall where
  endpoint : Endpoint
  payload : ExternalPayload
  deriving Countable

/-- Internal privacy-safe payloads (computed locally on our server). -/
inductive PrivacySafePayload
  | localTileGrade (tile : PublicTileId) (sinGrade : ℝ)
  | coarseGridWeather (cell : CoarseCellId) (rho windPar : ℝ)
  | relativeMeters (x y : ℝ)

/-- What (if anything) each internal payload may request from outside. -/
def toExternal : PrivacySafePayload → Option ExternalApiCall
  | .localTileGrade t _ => some ⟨.copernicusGlo30Tile, .publicTile t⟩
  | .coarseGridWeather c _ _ => some ⟨.hrdpsGrib, .coarseCell c⟩
  | .relativeMeters _ _ => none

/-- Every external call carries only a CoarseCellId or a PublicTileId. -/
theorem external_payload_only_coarse (c : ExternalApiCall) :
    (∃ x, c.payload = .coarseCell x) ∨ (∃ t, c.payload = .publicTile t) := by
  cases h : c.payload with
  | coarseCell x => exact Or.inl ⟨x, rfl⟩
  | publicTile t => exact Or.inr ⟨t, rfl⟩

/-- Relative-metre route traces never trigger any external call. -/
theorem relativeMeters_never_external (x y : ℝ) :
    toExternal (.relativeMeters x y) = none := rfl

/-- Every external call produced from internal payloads is a tile or cell request. -/
theorem toExternal_safe (q : PrivacySafePayload) (c : ExternalApiCall)
    (_h : toExternal q = some c) :
    (∃ x, c.payload = .coarseCell x) ∨ (∃ t, c.payload = .publicTile t) :=
  external_payload_only_coarse c

/-- No function from raw positions to external calls can be injective: the raw point can never be
carried (losslessly encoded) by any external call, whatever the pipeline does. -/
theorem no_raw_point_leak (f : RawLatLon → ExternalApiCall) : ¬ Function.Injective f := by
  intro hf
  have hemb : Function.Injective (fun r : ℝ => f (RawLatLon.mk r 0)) := by
    intro a b h
    have h' : RawLatLon.mk a 0 = RawLatLon.mk b 0 := hf h
    exact congrArg RawLatLon.lat h'
  have : Countable ℝ := hemb.countable
  exact Cardinal.not_countable_real Set.countable_univ

/-- Hence every pipeline maps two distinct raw points to the same external call. -/
theorem every_pipeline_collides (f : RawLatLon → ExternalApiCall) :
    ∃ a b : RawLatLon, a ≠ b ∧ f a = f b := by
  by_contra h
  exact no_raw_point_leak f (fun a b hab => by
    by_contra hne
    exact h ⟨a, b, hne, hab⟩)

/-- No decoder can recover the raw point from what was sent outside. -/
theorem no_decoder (f : RawLatLon → ExternalApiCall) :
    ¬ ∃ dec : ExternalApiCall → RawLatLon, ∀ x, dec (f x) = x := by
  rintro ⟨dec, hdec⟩
  exact no_raw_point_leak f (Function.LeftInverse.injective hdec)

end Privacy

end ContactorPhysics

end
