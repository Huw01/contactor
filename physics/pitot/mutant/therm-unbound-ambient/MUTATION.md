# therm-unbound-ambient

thermal model admits frames before the episode's Place + Open-Meteo is bound (or after it aged)

Diff vs clean gate:

```
- ThermGate ==
-   /\ episode # "None"
-   /\ PackHigh
-   /\ AmbientBound
+ ThermGate ==
+   /\ episode # "None"
+   /\ PackHigh   \* MUTANT: OutsideTemp alone, no bound fresh ambient
```
