# ramping-voltage-admitted-as-nominal

The LIVE consumer rule: PackVoltage >= 200 V is a valid closed-bus snapshot (MIN_PACK_VOLTAGE_V = 200.0), no BMSState check. A 200-330 V frame mid-precharge passes.

Expected to be caught by: `SnapshotClosedBus` (isolated: `SnapshotNominalVolt`)

## Edit

```tla
- SnapGate == obsFresh /\ obsVolt = "Nominal" /\ obsBms \in {"Support", "Active"}
+ SnapGate == obsFresh /\ obsVolt \in {"Ramping", "Nominal"}
```
