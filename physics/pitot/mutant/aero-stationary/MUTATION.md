# aero-stationary

aero gate trusts the latched GpsHeading instead of VehicleSpeed above the noise floor

Diff vs clean gate:

```
-   /\ speed = "Moving"
-   /\ heading = "Present"
+   /\ heading = "Present"   \* MUTANT: latched GpsHeading taken as proof of motion
```
