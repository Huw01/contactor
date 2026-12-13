---------------------------- MODULE BrakeEconomics ----------------------------
EXTENDS Integers

CONSTANTS MaxE, MaxLoss, MaxG, Sigma, MaxEvents, RateCents, Bug

States == {"Idle", "Drive", "Coast", "PureRegen", "BlendedFrictionBrake", "FsdInterventionBrake"}

E == 0..MaxE
L == 0..MaxLoss
GR == -MaxG..MaxG

VARIABLES state, obs, friction, noise, counted, cumWaste, cumCost, nEvents

vars == <<state, obs, friction, noise, counted, cumWaste, cumCost, nEvents>>

Obs == [
  brake: BOOLEAN,
  accel: BOOLEAN,
  ap: {"off", "on", "unknown"},
  ke: E,
  regen: E,
  aero: L,
  roll: L,
  grade: GR,
  trac: L
]

Residual(o) == o.ke + o.trac - o.regen - o.aero - o.roll - o.grade

Classify(o) ==
  IF o.ke = 0 /\ o.trac = 0 THEN "Idle"
  ELSE IF o.ke = 0 THEN "Drive"
  ELSE IF o.brake /\ ~o.accel /\ (Bug = "no_threshold" \/ Residual(o) >= Sigma) THEN "BlendedFrictionBrake"
  ELSE IF ~o.brake /\ o.ap # "off" /\ Residual(o) >= 2 * Sigma THEN "FsdInterventionBrake"
  ELSE IF o.regen > 0 THEN "PureRegen"
  ELSE "Coast"

Counts(s, o) ==
  s = "BlendedFrictionBrake" \/ (s = "FsdInterventionBrake" /\ o.ap = "on")

FrictionOf(s, o) ==
  IF Bug = "no_threshold" THEN (IF Counts(s, o) THEN Residual(o) ELSE 0)
  ELSE IF Bug = "regen_in_friction" /\ s = "PureRegen" THEN o.regen
  ELSE IF Counts(s, o) THEN IF Residual(o) > 0 THEN Residual(o) ELSE 0
  ELSE 0

Init ==
  /\ state = "Idle"
  /\ obs = [
       brake |-> FALSE,
       accel |-> FALSE,
       ap |-> "off",
       ke |-> 0,
       regen |-> 0,
       aero |-> 0,
       roll |-> 0,
       grade |-> 0,
       trac |-> 0
     ]
  /\ friction = 0
  /\ noise = 0
  /\ counted = FALSE
  /\ cumWaste = 0
  /\ cumCost = 0
  /\ nEvents = 0

Step ==
  /\ nEvents < MaxEvents
  /\ \E o \in Obs:
       LET s == Classify(o)
           f == FrictionOf(s, o)
           c == Counts(s, o)
       IN /\ state' = "Bogus"
          /\ obs' = o
          /\ friction' = f
          /\ noise' = IF Bug = "double_count" THEN Residual(o) ELSE Residual(o) - f
          /\ counted' = c
          /\ cumWaste' = cumWaste + (IF c THEN f ELSE 0)
          /\ cumCost' = cumCost + (IF c THEN f * RateCents ELSE 0)
          /\ nEvents' = nEvents + 1

Next == Step \/ (nEvents = MaxEvents /\ UNCHANGED vars)

Spec == Init /\ [][Next]_vars

TypeOK ==
  /\ state \in States
  /\ obs \in Obs
  /\ friction \in Int
  /\ noise \in Int
  /\ counted \in BOOLEAN
  /\ cumWaste \in Nat
  /\ cumCost \in Nat
  /\ nEvents \in 0..MaxEvents

EnergyConservation ==
  obs.ke + obs.trac = obs.regen + obs.aero + obs.roll + obs.grade + friction + noise

NonNegativeFrictionWaste == friction >= 0

PureRegenZeroWaste == state = "PureRegen" => friction = 0

WasteOnlyInFrictionStates ==
  friction > 0 => state \in {"BlendedFrictionBrake", "FsdInterventionBrake"}

NoSubSigmaBilling == counted => friction >= Sigma

AccelExcludesBrake == obs.accel => state # "BlendedFrictionBrake"

CostMatchesWaste == cumCost = cumWaste * RateCents

MonotonicCumulativeCost == [][cumWaste' >= cumWaste /\ cumCost' >= cumCost]_vars

NeverIdle == state # "Idle"
NeverDrive == state # "Drive"
NeverCoast == state # "Coast"
NeverPureRegen == state # "PureRegen"
NeverBlended == state # "BlendedFrictionBrake"
NeverFsd == state # "FsdInterventionBrake"

=============================================================================
