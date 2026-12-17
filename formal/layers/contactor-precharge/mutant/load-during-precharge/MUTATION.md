# load-during-precharge

Inverter / charger enabled while current still flows through the precharge resistor.

Expected to be caught by: `NoLoadOffBus`

## Edit

```tla
+PrechargeDrawsLoad ==
+  /\ hvState = "PrechargeActive" /\ load = "None"
+  /\ load' = "DriveOrCharge"
+  /\ UNCHANGED <<vars, hvState, bus, obsVolt, obsBms, faultFlag, snapBad, openBad>> /\ Restale
+
-     \/ AuxToggle \/ OpeningDone \/ WeldDetected \/ WeldCleared
+     \/ AuxToggle \/ PrechargeDrawsLoad \/ OpeningDone \/ WeldDetected \/ WeldCleared
```
