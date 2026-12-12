# sleep-skips-opening

HV layer forgets to open on sleep: base contactor goes Open while hvState stays MainClosed.

Expected to be caught by: `RefinesContactor`

## Edit

```tla
-   /\ hvState' = "Opening" /\ load' = "None"
+   /\ hvState' = "MainClosed" /\ load' = "None"
```
