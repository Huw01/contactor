# pwr-open-contactor

energy balance admits the ~60 V open-contactor PackVoltage (P = V*I) after a wake

Diff vs clean gate:

```
- PwrGate ==
-   /\ episode # "None"
-   /\ PackHigh
- 
+ PwrGate ==
+   /\ episode # "None"   \* MUTANT: no >= 200 V check
+ 
```
