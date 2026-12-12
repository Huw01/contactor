# load-during-precharge

Inverter / charger enabled while current still flows through the precharge resistor.

Expected to be caught by: `NoLoadOffBus`

## Edit

```tla
-      \/ AuxToggle \/ OpeningDone
+      \/ AuxToggle \/ PrechargeDrawsLoad \/ OpeningDone
```
