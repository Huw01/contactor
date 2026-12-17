# HV contactor / precharge sub-chart

Refines Contactor's binary `contactor ∈ {Open, Closed}` into the HV electrical sub-chart, TLC-checked on top of
`TeslaMetagraph.tla` (`EXTENDS`, loaded with `-DTLA-Library formal/statechart`, never copied).
Numbers below are from `bash formal/layers/contactor-precharge/regen.sh` (exit 0, about 27 s), run on 2026-12-12.

| file | what |
|---|---|
| HvContactorPrecharge.tla / .cfg | the layer: 16 invariants (`HTypeOK`, which includes Contactor `TypeOK`, five Contactor invariants, and 10 HV), `BoundIsTerminal`, and the deadlock check |
| mutant/<name>/ | 7 one-edit corruption mutants (MUTATION.md has the diff), `only-*.cfg` isolate a second invariant |
| witness/*.cfg | 10 branch / gate witnesses that TLC must violate |
| regen.sh | clean + mutants + witnesses → logs/summary.tsv, out/grounding.json, out/chart.mmd; exit 1 on any failure or a chart over 20 states |
| project_chart.py | projects TLC's full state graph (dot dump) onto (hvState, bus band) |

## Model

- **Physical ground truth (ghost, the consumer can't see it):** `hvState ∈ {Open, PrechargeActive, MainClosed, ActiveLoad, Opening, PrechargeTimeout, WeldFault}`,
  `bus ∈ {Collapsed <200 V, Ramping 200–330 V, Nominal ≥330 V}`, `load ∈ {None, Aux, DriveOrCharge}`.
- **Code-observable:** `obsVolt` (PackVoltage class), `obsBms` (BMSState, Fleet Telemetry field 160: Standby / Support / Drive|Charge / Fault / Weld),
  `obsFresh` (frame sampled after the last physical HV change, per A4), `faultFlag`.
- **Ghost latches:** `hvBad` (transition shape, set by `Track`, which is conjoined into **every** action, so a mutated action is caught too),
  `snapBad` (closed-bus BatterySnapshot admitted wrongly), `openBad` (`contactors_open = true` written wrongly).
- **Refinement map:** `hvState ∈ {MainClosed, ActiveLoad} ⇔ contactor = "Closed"`, an invariant checked in every state.
  Base actions are wrapped as `H<Action>`. `HContactorsClose` needs `PrechargeActive ∧ bus = Nominal`. `HCarFallsAsleep` goes to `Opening`.
  Drive and Charge go to `ActiveLoad`, and Park and charge-end go back to `MainClosed` + Aux.
- BMSState per HV state is an `inferred` mapping (Open/Precharge/Opening→Standby, MainClosed→Support, ActiveLoad→Drive|Charge, timeout→Fault, weld→Weld).

## Clean run (`measured`)

**No error: 65,465 states generated, 13,219 distinct, depth 28.** 16 invariants, `BoundIsTerminal`, and the deadlock check hold: HTypeOK, ValidOpenEpisodes, EpisodeMatchesPhase,
NoStaleContactorVoltage, EpisodeContextValid, ContactorMatchesPhase, RefinesContactor, CloseOnlyAfterPrecharge, ActiveLoadFromClosed,
NoLoadOffBus, ClosedBusNominal, ActiveLoadMatchesPhase, SnapshotClosedBus, SnapshotNominalVolt, OpenClaimTruthful, WeldBlocksOpenClaim, BoundIsTerminal, NoDeadlock.

Projected chart (`out/chart.mmd`): **13 states, 26 arrows** out of 13,219 TLC states. There is no arrow from Open into
Main contactors closed. The only way in is `Precharging, 330 V+ → mains close`.

## All runs (`logs/summary.tsv`)

| run | result | generated / distinct | depth | counterexample / witness trace |
|---|---|---|---|---|
| clean | No error has been found | 65465 / 13219 | 28 |  |
| mutant:load-during-precharge | NoLoadOffBus violated | 16 / 11 | 4 | Initial → HCarWakes → PrechargeStart → PrechargeDrawsLoad |
| mutant:ramping-voltage-admitted-as-nominal | SnapshotClosedBus violated | 252 / 101 | 7 | Initial → HCarWakes → HLinkComes → PrechargeStart → BusRamp → HvFrame → AdmitSnapshot |
| mutant:ramping-voltage-admitted-as-nominal:only-SnapshotNominalVolt | SnapshotNominalVolt violated | 252 / 101 | 7 | Initial → HCarWakes → HLinkComes → PrechargeStart → BusRamp → HvFrame → AdmitSnapshot |
| mutant:skip-precharge-direct-close | CloseOnlyAfterPrecharge violated | 8 / 6 | 4 | Initial → HCarWakes → HLinkComes → HContactorsClose |
| mutant:sleep-skips-opening | RefinesContactor violated | 505 / 181 | 8 | Initial → HCarWakes → HLinkComes → PrechargeStart → BusRamp → BusRamp → HContactorsClose → HCarFallsAsleep |
| mutant:stale-frame-snapshot | SnapshotClosedBus violated | 7338 / 2120 | 13 | Initial → HCarWakes → HLinkComes → PrechargeStart → BusRamp → BusRamp → HContactorsClose → HvFrame → HCarFallsAsleep → OpeningDone → HCarWakes → HLinkComes → AdmitSnapshot |
| mutant:voltage-only-330 | SnapshotClosedBus violated | 266 / 109 | 7 | Initial → HCarWakes → HLinkComes → PrechargeStart → WeldDetected → HvFrame → AdmitSnapshot |
| mutant:weld-fault-ignored-on-sleep | OpenClaimTruthful violated | 262 / 106 | 7 | Initial → HCarWakes → HLinkComes → PrechargeStart → WeldDetected → HvFrame → ClaimOpen |
| mutant:weld-fault-ignored-on-sleep:only-WeldBlocksOpenClaim | WeldBlocksOpenClaim violated | 262 / 106 | 7 | Initial → HCarWakes → HLinkComes → PrechargeStart → WeldDetected → HvFrame → ClaimOpen |
| witness:NeverActiveLoad | NeverActiveLoad violated | 503 / 179 | 8 | Initial → HCarWakes → HLinkComes → PrechargeStart → BusRamp → BusRamp → HContactorsClose → HDriverStartsDriving |
| witness:NeverRealWake | NeverRealWake violated | 7255 / 2108 | 13 | Initial → HCarWakes → HLinkComes → PrechargeStart → BusRamp → BusRamp → HContactorsClose → HCarFallsAsleep → WeldDetected → HCarWakes → HLinkComes → WeldCleared → HvFrame |
| witness:NeverFaultFlag | NeverFaultFlag violated | 256 / 103 | 7 | Initial → HCarWakes → HLinkComes → PrechargeStart → PrechargeTimesOut → HvFrame → FlagFault |
| witness:NeverMainClosed | NeverMainClosed violated | 234 / 93 | 7 | Initial → HCarWakes → HLinkComes → PrechargeStart → BusRamp → BusRamp → HContactorsClose |
| witness:NeverOpenClaim | NeverOpenClaim violated | 11 / 8 | 4 | Initial → HCarWakes → HLinkComes → HvFrame |
| witness:NeverOpening | NeverOpening violated | 505 / 181 | 8 | Initial → HCarWakes → HLinkComes → PrechargeStart → BusRamp → BusRamp → HContactorsClose → HCarFallsAsleep |
| witness:NeverPrechargeActive | NeverPrechargeActive violated | 6 / 4 | 3 | Initial → HCarWakes → PrechargeStart |
| witness:NeverPrechargeTimeout | NeverPrechargeTimeout violated | 15 / 10 | 4 | Initial → HCarWakes → PrechargeStart → PrechargeTimesOut |
| witness:NeverSnapshot | NeverSnapshot violated | 507 / 183 | 8 | Initial → HCarWakes → HLinkComes → PrechargeStart → BusRamp → BusRamp → HContactorsClose → HvFrame |
| witness:NeverWeldFault | NeverWeldFault violated | 16 / 11 | 4 | Initial → HCarWakes → PrechargeStart → WeldDetected |

7/7 mutants caught (9/9 runs including the isolated ones). 10/10 witnesses opened, so no invariant is vacuous.

## Findings for the live consumer (`measured` in the model, `inferred` for the car)

1. **The live 200 V rule lets Ramping frames through.** `MIN_PACK_VOLTAGE_V` is 200 V in `engine/src/domain.rs`, the same floor as the Ramping band. That is exactly
   mutant `ramping-voltage-admitted-as-nominal`. A frame sampled mid-precharge (200–330 V, mains still open) becomes a closed-bus BatterySnapshot (depth 7).
   Precharge takes well under a second, so this is rare in practice (`guess`), but it can happen.
2. **Raising the threshold to 330 V isn't enough** (`voltage-only-330`). End-of-precharge and a full weld both read Nominal with the mains not
   legitimately closed. The gate needs **BMSState ∈ {Support, Drive, Charge}**.
3. **`contactors_open = true` from `< 200 V` alone is unsafe** (`weld-fault-ignored-on-sleep`). A single-pole weld can read ~60 V like a healthy open bus.
   The gate needs **BMSState = Standby**, and Weld/Fault must raise a flag instead.
4. **One frame can't tell Open from PrechargeActive** (both read <200 V + Standby), so the claim means "main contactors open", never
   "HV de-energised". The first clean run caught this, and the claim's ghost was narrowed to `MainsOpen`.
5. **Freshness matters** (`stale-frame-snapshot`). A latched Nominal/Support from before sleep becomes a snapshot after the next wake (depth 13).
6. **`BMSState` is not in `config/vehicle-fields.example.json`** (`PackVoltage` is). Adding it is one field, about $0.07/mo (`guess`, in line with the pitot estimate).
   It only changes on HV transitions, so with `delivery_policy` latest it's cheap.

## Voltage pin

| t | PackVoltage | band | model state |
|---|---|---|---|
| wake frame | 60.46 V | Collapsed | `Open` (or `PrechargeActive`, same frame), `obsBms = Standby`, so `ClaimOpen` is allowed and the snapshot is refused |
| +11 s | 359.59 V | Nominal | `PrechargeStart → BusRamp ×2 → HContactorsClose → MainClosed`, `obsBms = Support`, so `AdmitSnapshot` |

Witness `NeverRealWake` (healthy `Open`, fresh Collapsed frame, Waking, ParkSession kept open through sleep) is violated at depth 13.
BFS's shortest path to it goes through a weld clear, which itself shows that the 60 V frame alone says nothing about weld health.

## Gate sketch

Not in the tree. TLC checks `HvContactorPrecharge.tla`. The engine bus floor is `MIN_PACK_VOLTAGE_V` in `engine/src/domain.rs`.

```rust
/// DC-link band from PackVoltage. Thresholds match the TLA+ bands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BusBand { Collapsed, Ramping, Nominal }
impl BusBand {
    pub const RAMPING_MIN_V: f64 = 200.0;
    pub const NOMINAL_MIN_V: f64 = 330.0;
    pub fn classify(pack_voltage_v: f64) -> Self {
        if pack_voltage_v >= Self::NOMINAL_MIN_V { Self::Nominal }
        else if pack_voltage_v >= Self::RAMPING_MIN_V { Self::Ramping }
        else { Self::Collapsed }
    }
}

/// Fleet Telemetry BMSState (field 160), collapsed to what the gates need.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Bms { Standby, Support, Active /* Drive | Charge */, Fault, Weld, Unknown }

/// A PackVoltage + BMSState pair from ONE frame, stamped so staleness is explicit (A4).
#[derive(Clone, Copy, Debug)]
pub struct HvFrame { pub band: BusBand, pub pack_voltage_v: f64, pub bms: Bms, pub at: i64 /* unix s */ }

/// Proof tokens: only constructible through the gates below (SnapGate / OpenGate in the spec).
pub struct ClosedBus(f64);   // pack_voltage_v, guaranteed Nominal + Support|Active + fresh
pub struct MainsOpen;        // contactors_open = true is truthful
pub enum HvFault { Weld, Fault }

pub enum HvVerdict { Closed(ClosedBus), Open(MainsOpen), Fault(HvFault), Indeterminate }

impl HvFrame {
    /// fresh = sampled after the last HV-relevant change the consumer knows about (same frame batch as the snapshot).
    pub fn verdict(&self, fresh: bool) -> HvVerdict {
        if !fresh { return HvVerdict::Indeterminate; }
        match (self.bms, self.band) {
            (Bms::Weld, _) => HvVerdict::Fault(HvFault::Weld),
            (Bms::Fault, _) => HvVerdict::Fault(HvFault::Fault),
            (Bms::Support | Bms::Active, BusBand::Nominal) => HvVerdict::Closed(ClosedBus(self.pack_voltage_v)),
            (Bms::Standby, BusBand::Collapsed) => HvVerdict::Open(MainsOpen),
            _ => HvVerdict::Indeterminate, // Ramping, end-of-precharge Nominal+Standby, Unknown: write nothing
        }
    }
}

impl ClosedBus { pub fn pack_voltage_v(&self) -> f64 { self.0 } }

// BatterySnapshot takes the token, so an unchecked voltage can't be written:
// fn write_battery_snapshot(&mut self, bus: ClosedBus, ...) -> Result<()>;
// fn mark_contactors_open(&mut self, _: MainsOpen, ...) -> Result<()>;   // pack_voltage_v = null
// fn raise_hv_fault(&mut self, f: HvFault, ...) -> Result<()>;           // faultFlag
```

Until `BMSState` is streamed, `bms = Unknown` makes `verdict` return `Indeterminate` for everything. Keep the current
200 V behaviour behind a `legacy_voltage_only` switch, and tighten it to `>= 330 V` in the meantime. Findings 1–3 above
still apply to that legacy mode.

## Regenerate

```sh
bash formal/layers/contactor-precharge/regen.sh   # exit 0 = clean holds, 7/7 mutants caught, 10/10 witnesses open, chart <= 20 states
```
