# therm-charge-as-soak

regime tag from Gear only: a ParkCharge or HVAC-on frame is tagged passive Soak

Diff vs clean gate:

```
-     [] episode = "ParkCharge" -> "ChargeThermal"
-     [] hvac = "On"            -> "Preheat"
- 
+     \* MUTANT: classifier keys on Gear only; ParkCharge and HVAC-on frames fall through to Soak
+ 
```
