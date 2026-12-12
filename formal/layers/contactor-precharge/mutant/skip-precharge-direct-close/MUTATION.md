# skip-precharge-direct-close

BMS closes the mains straight from Open (no precharge), slamming the DC-link caps; bus jumps to Nominal so only the transition-shape ghost can see it.

Expected to be caught by: `CloseOnlyAfterPrecharge`

## Edit

```tla
-   /\ hvState = "PrechargeActive" /\ bus = "Nominal"
-   /\ hvState' = "MainClosed" /\ load' = "None"
-   /\ UNCHANGED <<bus, obsVolt, obsBms, faultFlag, snapBad, openBad>> /\ Restale
+   /\ hvState \in {"Open", "PrechargeActive"}
+   /\ hvState' = "MainClosed" /\ load' = "None" /\ bus' = "Nominal"
+   /\ UNCHANGED <<obsVolt, obsBms, faultFlag, snapBad, openBad>> /\ Restale
```
