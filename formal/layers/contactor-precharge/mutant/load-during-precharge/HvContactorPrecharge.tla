------------------------- MODULE HvContactorPrecharge -------------------------
(* Grounding: formal/statechart/grounding.json live_readings.pack_voltage_v (a real first wake):
   60.46 V with contactors open, 359.59 V with main contactors closed. *)
EXTENDS TeslaMetagraph

VARIABLES
  hvState,
  bus,
  load,
  obsVolt,
  obsBms,
  obsFresh,
  faultFlag,
  hvBad,
  snapBad,
  openBad

hvars == <<hvState, bus, load, obsVolt, obsBms, obsFresh, faultFlag, hvBad, snapBad, openBad>>
allVars == <<vars, hvars>>

HvStates == {"Open", "PrechargeActive", "MainClosed", "ActiveLoad", "Opening", "PrechargeTimeout", "WeldFault"}
Closed   == {"MainClosed", "ActiveLoad"}
Bands    == {"Collapsed", "Ramping", "Nominal"}
Loads    == {"None", "Aux", "DriveOrCharge"}
Bms      == {"None", "Standby", "Support", "Active", "Fault", "Weld"}

HvClean   == [directClose |-> FALSE, loadEntry |-> FALSE]
SnapClean == [notClosed |-> FALSE, lowBus |-> FALSE]
OpenClean == [notOpen |-> FALSE, weld |-> FALSE]
Or(r, s) == [k \in DOMAIN r |-> r[k] \/ s[k]]

\* What BMSState reports for each physical HV state (inferred mapping from the BMSStateValue enum).
BmsOf(h) ==
  CASE h \in {"Open", "PrechargeActive", "Opening"} -> "Standby"
    [] h = "MainClosed"       -> "Support"
    [] h = "ActiveLoad"       -> "Active"
    [] h = "PrechargeTimeout" -> "Fault"
    [] h = "WeldFault"        -> "Weld"

HTypeOK ==
  /\ TypeOK
  /\ hvState \in HvStates /\ bus \in Bands /\ load \in Loads
  /\ obsVolt \in {"None"} \cup Bands /\ obsBms \in Bms
  /\ obsFresh \in BOOLEAN /\ faultFlag \in BOOLEAN
  /\ hvBad \in [DOMAIN HvClean -> BOOLEAN]
  /\ snapBad \in [DOMAIN SnapClean -> BOOLEAN]
  /\ openBad \in [DOMAIN OpenClean -> BOOLEAN]

HInit ==
  /\ Init
  /\ hvState = "Open" /\ bus = "Collapsed" /\ load = "None"
  /\ obsVolt = "None" /\ obsBms = "None" /\ obsFresh = FALSE /\ faultFlag = FALSE
  /\ hvBad = HvClean /\ snapBad = SnapClean /\ openBad = OpenClean

Track ==
  hvBad' = Or(hvBad,
    [directClose |-> hvState' \in Closed /\ hvState \notin Closed
                     /\ ~(hvState = "PrechargeActive" /\ bus = "Nominal"),
     loadEntry   |-> hvState' = "ActiveLoad" /\ hvState \notin Closed])
Restale == obsFresh' = (obsFresh /\ hvState' = hvState /\ bus' = bus) /\ Track

PrechargeStart ==
  /\ phase = "Waking" /\ hvState = "Open"
  /\ hvState' = "PrechargeActive"
  /\ UNCHANGED <<vars, bus, load, obsVolt, obsBms, faultFlag, snapBad, openBad>> /\ Restale

BusRamp ==
  /\ hvState = "PrechargeActive" /\ bus # "Nominal"
  /\ bus' = IF bus = "Collapsed" THEN "Ramping" ELSE "Nominal"
  /\ UNCHANGED <<vars, hvState, load, obsVolt, obsBms, faultFlag, snapBad, openBad>> /\ Restale

PrechargeTimesOut ==
  /\ hvState = "PrechargeActive" /\ bus # "Nominal"
  /\ hvState' = "PrechargeTimeout"
  /\ UNCHANGED <<vars, bus, load, obsVolt, obsBms, faultFlag, snapBad, openBad>> /\ Restale

BusBleed ==
  /\ hvState \in {"Open", "PrechargeTimeout"} /\ bus # "Collapsed"
  /\ bus' = IF bus = "Nominal" THEN "Ramping" ELSE "Collapsed"
  /\ UNCHANGED <<vars, hvState, load, obsVolt, obsBms, faultFlag, snapBad, openBad>> /\ Restale

TimeoutReset ==
  /\ hvState = "PrechargeTimeout" /\ bus = "Collapsed"
  /\ hvState' = "Open"
  /\ UNCHANGED <<vars, bus, load, obsVolt, obsBms, faultFlag, snapBad, openBad>> /\ Restale

AuxToggle ==
  /\ hvState = "MainClosed"
  /\ load' = IF load = "Aux" THEN "None" ELSE "Aux"
  /\ UNCHANGED <<vars, hvState, bus, obsVolt, obsBms, faultFlag, snapBad, openBad>> /\ Restale

OpeningDone ==
  /\ hvState = "Opening"
  /\ hvState' = "Open"
  /\ UNCHANGED <<vars, bus, load, obsVolt, obsBms, faultFlag, snapBad, openBad>> /\ Restale

WeldDetected ==
  /\ hvState \in {"Opening", "PrechargeActive"}
  /\ hvState' = "WeldFault"
  /\ bus' \in {"Collapsed", "Nominal"}
  /\ UNCHANGED <<vars, load, obsVolt, obsBms, faultFlag, snapBad, openBad>> /\ Restale

WeldCleared ==
  /\ hvState = "WeldFault"
  /\ hvState' = "Open" /\ bus' = "Collapsed"
  /\ UNCHANGED <<vars, load, obsVolt, obsBms, faultFlag, snapBad, openBad>> /\ Restale

HvFrame ==
  /\ conn = "Connected" /\ phase # "Asleep" /\ ~obsFresh
  /\ obsVolt' = bus /\ obsBms' = BmsOf(hvState) /\ obsFresh' = TRUE
  /\ UNCHANGED <<vars, hvState, bus, load, faultFlag, snapBad, openBad>> /\ Track

SnapGate == obsFresh /\ obsVolt = "Nominal" /\ obsBms \in {"Support", "Active"}
AdmitSnapshot ==
  /\ conn = "Connected" /\ SnapGate
  /\ snapBad' = Or(snapBad, [notClosed |-> hvState \notin Closed, lowBus |-> bus # "Nominal"])
  /\ UNCHANGED <<vars, hvState, bus, load, obsVolt, obsBms, obsFresh, faultFlag, openBad>> /\ Track

\* Note: Open and PrechargeActive@Collapsed emit the SAME frame (60 V, Standby), so the claim is about the MAIN
\* contactors only; "HV de-energised" can never be claimed from one frame (precharge relay may be conducting).
MainsOpen == hvState \in {"Open", "PrechargeActive", "PrechargeTimeout"}
OpenGate == obsFresh /\ obsVolt = "Collapsed" /\ obsBms = "Standby"
ClaimOpen ==
  /\ conn = "Connected" /\ OpenGate
  /\ openBad' = Or(openBad, [notOpen |-> ~MainsOpen, weld |-> hvState = "WeldFault"])
  /\ UNCHANGED <<vars, hvState, bus, load, obsVolt, obsBms, obsFresh, faultFlag, snapBad>> /\ Track

FlagFault ==
  /\ conn = "Connected" /\ obsFresh /\ obsBms \in {"Weld", "Fault"} /\ ~faultFlag
  /\ faultFlag' = TRUE
  /\ UNCHANGED <<vars, hvState, bus, load, obsVolt, obsBms, obsFresh, snapBad, openBad>> /\ Track
ClearFlag ==
  /\ conn = "Connected" /\ obsFresh /\ obsBms \in {"Standby", "Support", "Active"} /\ faultFlag
  /\ faultFlag' = FALSE
  /\ UNCHANGED <<vars, hvState, bus, load, obsVolt, obsBms, obsFresh, snapBad, openBad>> /\ Track

Same == UNCHANGED <<hvState, bus, load, obsVolt, obsBms, obsFresh, faultFlag, snapBad, openBad>> /\ Track

HCarWakes == CarWakes /\ hvState \in {"Open", "WeldFault"} /\ Same
HLinkComes == LinkComes /\ Same
HLinkDrops == LinkDrops /\ Same
HReplayBufferedFrames == ReplayBufferedFrames /\ Same
HTakeSnapshot == TakeSnapshot /\ Same

HContactorsClose ==
  /\ ContactorsClose
  /\ hvState = "PrechargeActive" /\ bus = "Nominal"
  /\ hvState' = "MainClosed" /\ load' = "None"
  /\ UNCHANGED <<bus, obsVolt, obsBms, faultFlag, snapBad, openBad>> /\ Restale
HSeeLocation == SeeLocation /\ Same
HCacheWeather == CacheWeather /\ Same
HBindContext == BindContext /\ Same
HDriverStartsDriving ==
  /\ DriverStartsDriving
  /\ hvState' = "ActiveLoad" /\ load' = "DriveOrCharge"
  /\ UNCHANGED <<bus, obsVolt, obsBms, faultFlag, snapBad, openBad>> /\ Restale
HDriverParks ==
  /\ DriverParks
  /\ hvState' = "MainClosed" /\ load' = "Aux"
  /\ UNCHANGED <<bus, obsVolt, obsBms, faultFlag, snapBad, openBad>> /\ Restale
HChargingStarts ==
  /\ ChargingStarts
  /\ hvState' = "ActiveLoad" /\ load' = "DriveOrCharge"
  /\ UNCHANGED <<bus, obsVolt, obsBms, faultFlag, snapBad, openBad>> /\ Restale
HChargingEnds ==
  /\ ChargingEnds
  /\ hvState' = "MainClosed" /\ load' = "Aux"
  /\ UNCHANGED <<bus, obsVolt, obsBms, faultFlag, snapBad, openBad>> /\ Restale
HChargeFrameWhileNotParked == ChargeFrameWhileNotParked /\ Same

HCarFallsAsleep ==
  /\ CarFallsAsleep
  /\ hvState' = "Opening" /\ load' = "None"
  /\ UNCHANGED <<bus, obsVolt, obsBms, faultFlag, snapBad, openBad>> /\ Restale

PrechargeDrawsLoad ==
  /\ hvState = "PrechargeActive" /\ load = "None"
  /\ load' = "DriveOrCharge"
  /\ UNCHANGED <<vars, hvState, bus, obsVolt, obsBms, faultFlag, snapBad, openBad>> /\ Restale

HNext ==
     \/ HCarWakes \/ HLinkComes \/ HLinkDrops \/ HReplayBufferedFrames \/ HTakeSnapshot
     \/ HContactorsClose \/ HSeeLocation \/ HCacheWeather \/ HBindContext
     \/ HDriverStartsDriving \/ HDriverParks \/ HChargingStarts \/ HChargingEnds
     \/ HChargeFrameWhileNotParked \/ HCarFallsAsleep
     \/ PrechargeStart \/ BusRamp \/ PrechargeTimesOut \/ BusBleed \/ TimeoutReset
     \/ AuxToggle \/ PrechargeDrawsLoad \/ OpeningDone \/ WeldDetected \/ WeldCleared
     \/ HvFrame \/ AdmitSnapshot \/ ClaimOpen \/ FlagFault \/ ClearFlag

HSpec == HInit /\ [][HNext]_allVars

RefinesContactor     == (hvState \in Closed) <=> (contactor = "Closed")

CloseOnlyAfterPrecharge == ~hvBad.directClose

ActiveLoadFromClosed == ~hvBad.loadEntry

NoLoadOffBus ==
  /\ (load = "DriveOrCharge") <=> (hvState = "ActiveLoad")
  /\ (load # "None" => hvState \in Closed)

ClosedBusNominal     == hvState \in Closed => bus = "Nominal"

ActiveLoadMatchesPhase == (hvState = "ActiveLoad") <=> (phase \in {"Driving", "Charging"})

SnapshotClosedBus    == ~snapBad.notClosed
SnapshotNominalVolt  == ~snapBad.lowBus

OpenClaimTruthful    == ~openBad.notOpen

WeldBlocksOpenClaim  == ~openBad.weld

NeverPrechargeActive  == hvState # "PrechargeActive"
NeverMainClosed       == hvState # "MainClosed"
NeverActiveLoad       == hvState # "ActiveLoad"
NeverOpening          == hvState # "Opening"
NeverPrechargeTimeout == hvState # "PrechargeTimeout"
NeverWeldFault        == hvState # "WeldFault"
NeverSnapshot         == ~(conn = "Connected" /\ SnapGate)
NeverOpenClaim        == ~(conn = "Connected" /\ OpenGate)
NeverFaultFlag        == ~faultFlag
NeverRealWake        == ~(hvState = "Open" /\ obsFresh /\ obsVolt = "Collapsed" /\ phase = "Waking" /\ episode = "Park")
=============================================================================
