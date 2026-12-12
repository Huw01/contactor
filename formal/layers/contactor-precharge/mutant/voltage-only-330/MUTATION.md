# voltage-only-330

Raise the threshold to 330 V but still ignore BMSState: end-of-precharge (Nominal, mains still open) and a full weld both pass as a closed-bus snapshot.

Expected to be caught by: `SnapshotClosedBus`

## Edit

```tla
- SnapGate == obsFresh /\ obsVolt = "Nominal" /\ obsBms \in {"Support", "Active"}
+ SnapGate == obsFresh /\ obsVolt = "Nominal"
```
