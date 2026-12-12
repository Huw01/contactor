# pwr-charge-overlap

Trip energy balance uses the latched last ChargingPower value after unplug + drive away

Diff vs clean gate:

```
-   /\ (Classify = "DriveThermal" => chgPwr = "Zero")
- 
+   \* MUTANT: latched DC/ACChargingPower not checked in Trip balance
+ 
```
