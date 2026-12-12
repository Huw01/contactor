# stale-frame-snapshot

Trust the latched PackVoltage/BMSState (delivery_policy latest) without checking it was sampled after the last HV change.

Expected to be caught by: `SnapshotClosedBus`

## Edit

```tla
- SnapGate == obsFresh /\ obsVolt = "Nominal" /\ obsBms \in {"Support", "Active"}
+ SnapGate == obsVolt = "Nominal" /\ obsBms \in {"Support", "Active"}
```
