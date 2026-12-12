---------------------------- MODULE PitotPhysics ----------------------------
(* Fleet Telemetry quirk modelled on purpose: delivery_policy "latest" (config/vehicle-fields.example.json)
   keeps the last value of a field, so GpsHeading and DC/ACChargingPower stay present/live after the car
   stops or unplugs. *)
EXTENDS TeslaMetagraph

VARIABLES
  speed,
  heading,
  wxAge,
  hvac,
  chgPwr,
  aeroBad,
  thermBad,
  pwrBad

pvars == <<speed, heading, wxAge, hvac, chgPwr, aeroBad, thermBad, pwrBad>>
allVars == <<vars, pvars>>

Speeds  == {"Stopped", "Creep", "Moving"}
Regimes == {"Soak", "Preheat", "ChargeThermal", "DriveThermal"}

AeroClean  == [notDriving |-> FALSE, open |-> FALSE, stationary |-> FALSE, staleWx |-> FALSE]
ThermClean == [open |-> FALSE, unbound |-> FALSE, mislabeled |-> FALSE, soakNotPassive |-> FALSE]
PwrClean   == [lowVolt |-> FALSE, chargeInDrive |-> FALSE, mislabeled |-> FALSE]

Or(r, s) == [k \in DOMAIN r |-> r[k] \/ s[k]]

PTypeOK ==
  /\ TypeOK
  /\ speed \in Speeds
  /\ heading \in {"None", "Present"}
  /\ wxAge \in {"Fresh", "Aged"}
  /\ hvac \in {"Off", "On"}
  /\ chgPwr \in {"Zero", "Live"}
  /\ aeroBad \in [DOMAIN AeroClean -> BOOLEAN]
  /\ thermBad \in [DOMAIN ThermClean -> BOOLEAN]
  /\ pwrBad \in [DOMAIN PwrClean -> BOOLEAN]

PInit ==
  /\ Init
  /\ speed = "Stopped" /\ heading = "None" /\ wxAge = "Aged"
  /\ hvac = "Off" /\ chgPwr = "Zero"
  /\ aeroBad = AeroClean /\ thermBad = ThermClean /\ pwrBad = PwrClean

PhysRegime ==
  IF phase = "Driving" THEN "DriveThermal"
  ELSE IF phase = "Charging" THEN "ChargeThermal"
  ELSE IF hvac = "On" THEN "Preheat"
  ELSE "Soak"

AmbientFresh == cache = "PlaceWx" /\ wxAge = "Fresh"

Classify ==
  CASE episode = "Trip"       -> "DriveThermal"
    [] episode = "ParkCharge" -> "ChargeThermal"
    [] hvac = "On"            -> "Preheat"
    [] OTHER                  -> "Soak"

PackHigh == BusVolt(contactor) = "High"

AmbientBound == ctx = "Bound" /\ cache = "PlaceWx" /\ wxAge = "Fresh"

AeroGate ==
  /\ episode = "Trip"
  /\ ctx = "Bound" /\ cache = "PlaceWx"
  /\ speed = "Moving"
  /\ heading = "Present"

ThermGate ==
  /\ episode # "None"
  /\ PackHigh
  /\ AmbientBound

PwrGate ==
  /\ episode # "None"
  /\ PackHigh
  /\ (Classify = "DriveThermal" => chgPwr = "Zero")

SpeedFrame ==
  /\ phase = "Driving" /\ conn = "Connected"
  /\ speed' \in Speeds \ {speed}
  /\ UNCHANGED <<vars, heading, wxAge, hvac, chgPwr, aeroBad, thermBad, pwrBad>>

HeadingFrame ==
  /\ phase = "Driving" /\ conn = "Connected" /\ speed = "Moving" /\ heading = "None"
  /\ heading' = "Present"
  /\ UNCHANGED <<vars, speed, wxAge, hvac, chgPwr, aeroBad, thermBad, pwrBad>>

WeatherAges ==
  /\ phase = "Driving" /\ speed = "Moving" /\ wxAge = "Fresh"
  /\ wxAge' = "Aged"
  /\ UNCHANGED <<vars, speed, heading, hvac, chgPwr, aeroBad, thermBad, pwrBad>>

WeatherRefresh ==
  /\ conn = "Connected" /\ cache = "PlaceWx" /\ wxAge = "Aged"
  /\ wxAge' = "Fresh"
  /\ UNCHANGED <<vars, speed, heading, hvac, chgPwr, aeroBad, thermBad, pwrBad>>

HvacToggles ==
  /\ phase \in {"Parked", "Driving", "Charging"} /\ conn = "Connected"
  /\ hvac' = IF hvac = "On" THEN "Off" ELSE "On"
  /\ UNCHANGED <<vars, speed, heading, wxAge, chgPwr, aeroBad, thermBad, pwrBad>>

ChargePowerFrame ==
  /\ conn = "Connected" /\ phase # "Asleep"
  /\ chgPwr' = IF phase = "Charging" THEN "Live" ELSE "Zero"
  /\ chgPwr' # chgPwr
  /\ UNCHANGED <<vars, speed, heading, wxAge, hvac, aeroBad, thermBad, pwrBad>>

AdmitAero ==
  /\ conn = "Connected" /\ AeroGate
  /\ aeroBad' = Or(aeroBad, [notDriving |-> phase # "Driving",
                             open       |-> contactor # "Closed",
                             stationary |-> speed # "Moving",
                             staleWx    |-> ~(AmbientFresh /\ ctx = "Bound")])
  /\ UNCHANGED <<vars, speed, heading, wxAge, hvac, chgPwr, thermBad, pwrBad>>

AdmitThermal ==
  /\ conn = "Connected" /\ ThermGate
  /\ thermBad' = Or(thermBad, [open           |-> contactor # "Closed",
                               unbound        |-> ~(AmbientFresh /\ ctx = "Bound"),
                               mislabeled     |-> Classify # PhysRegime,
                               soakNotPassive |-> Classify = "Soak" /\
                                                  (hvac = "On" \/ phase \in {"Charging", "Driving"})])
  /\ UNCHANGED <<vars, speed, heading, wxAge, hvac, chgPwr, aeroBad, pwrBad>>

AdmitPower ==
  /\ conn = "Connected" /\ PwrGate
  /\ pwrBad' = Or(pwrBad, [lowVolt       |-> contactor # "Closed",
                           chargeInDrive |-> phase = "Driving" /\ chgPwr = "Live",
                           mislabeled    |-> Classify # PhysRegime])
  /\ UNCHANGED <<vars, speed, heading, wxAge, hvac, chgPwr, aeroBad, thermBad>>

Follow ==
  /\ speed' = IF phase' = "Driving" /\ phase = "Driving" THEN speed ELSE "Stopped"
  /\ UNCHANGED heading
  /\ wxAge' = IF cache' = "PlaceWx" /\ cache # "PlaceWx" THEN "Fresh"
              ELSE IF cache' # "PlaceWx" THEN "Aged" ELSE wxAge
  /\ hvac' = IF phase' \in {"Asleep", "Waking"} THEN "Off" ELSE hvac
  /\ chgPwr' = IF phase' = "Charging" /\ phase # "Charging" THEN "Live" ELSE chgPwr
  /\ UNCHANGED <<aeroBad, thermBad, pwrBad>>

PCarWakes == CarWakes /\ Follow
PLinkComes == LinkComes /\ Follow
PLinkDrops == LinkDrops /\ Follow
PReplayBufferedFrames == ReplayBufferedFrames /\ Follow
PTakeSnapshot == TakeSnapshot /\ Follow
PContactorsClose == ContactorsClose /\ Follow
PSeeLocation == SeeLocation /\ Follow
PCacheWeather == CacheWeather /\ Follow
PBindContext == BindContext /\ Follow
PDriverStartsDriving == DriverStartsDriving /\ Follow
PDriverParks == DriverParks /\ Follow
PChargingStarts == ChargingStarts /\ Follow
PChargingEnds == ChargingEnds /\ Follow
PChargeFrameWhileNotParked == ChargeFrameWhileNotParked /\ Follow
PCarFallsAsleep == CarFallsAsleep /\ Follow

PNext ==
  \/ PCarWakes
  \/ PLinkComes
  \/ PLinkDrops
  \/ PReplayBufferedFrames
  \/ PTakeSnapshot
  \/ PContactorsClose
  \/ PSeeLocation
  \/ PCacheWeather
  \/ PBindContext
  \/ PDriverStartsDriving
  \/ PDriverParks
  \/ PChargingStarts
  \/ PChargingEnds
  \/ PChargeFrameWhileNotParked
  \/ PCarFallsAsleep
  \/ SpeedFrame \/ HeadingFrame \/ WeatherAges \/ WeatherRefresh \/ HvacToggles \/ ChargePowerFrame
  \/ AdmitAero \/ AdmitThermal \/ AdmitPower

PSpec == PInit /\ [][PNext]_allVars

AeroOnlyOnTrip         == ~aeroBad.notDriving /\ ~aeroBad.open
AeroOnlyMoving         == ~aeroBad.stationary
AeroWeatherFresh       == ~aeroBad.staleWx

ThermalClosedBus       == ~thermBad.open
ThermalAmbientBound    == ~thermBad.unbound
ThermalRegimeTruthful  == ~thermBad.mislabeled
PassiveSoakIsPassive   == ~thermBad.soakNotPassive

PowerClosedBus         == ~pwrBad.lowVolt
PowerNoChargeInDrive   == ~pwrBad.chargeInDrive
PowerRegimeTruthful    == ~pwrBad.mislabeled

NeverAero          == ~(conn = "Connected" /\ AeroGate)
NeverSoak          == ~(conn = "Connected" /\ ThermGate /\ Classify = "Soak")
NeverPreheat       == ~(conn = "Connected" /\ ThermGate /\ Classify = "Preheat")
NeverChargeThermal == ~(conn = "Connected" /\ ThermGate /\ Classify = "ChargeThermal")
NeverDriveThermal  == ~(conn = "Connected" /\ ThermGate /\ Classify = "DriveThermal")
NeverPowerDrive    == ~(conn = "Connected" /\ PwrGate /\ Classify = "DriveThermal")
NeverPowerCharge   == ~(conn = "Connected" /\ PwrGate /\ Classify = "ChargeThermal")
=============================================================================
