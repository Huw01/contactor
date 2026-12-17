# aero-stale-wx

CdA fit trusts the weather bound at trip start; after 10 km / 15 min it is another place's wind and rho

Diff vs clean gate:

```
-  /\ AmbientBound
+  /\ ctx = "Bound" /\ cache = "PlaceWx"
```
