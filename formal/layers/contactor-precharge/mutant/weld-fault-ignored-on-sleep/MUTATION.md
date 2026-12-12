# weld-fault-ignored-on-sleep

The LIVE consumer rule for contactors_open = true: PackVoltage < 200 V, no BMSState check. A single-pole weld reading ~60 V is claimed open.

Expected to be caught by: `OpenClaimTruthful` (isolated: `WeldBlocksOpenClaim`)

## Edit

```tla
- OpenGate == obsFresh /\ obsVolt = "Collapsed" /\ obsBms = "Standby"
+ OpenGate == obsFresh /\ obsVolt = "Collapsed"
```
