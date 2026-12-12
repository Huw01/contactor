# aero-stale-wx

CdA fit trusts the weather bound at trip start; after 10 km / 15 min it is another place's wind and rho

Diff vs clean gate:

```
-   /\ AmbientBound
-   /\ speed = "Moving"
+   /\ ctx = "Bound" /\ cache = "PlaceWx"   \* MUTANT: trusts the trip binding made at departure; ignores wxAge
+   /\ speed = "Moving"
```
