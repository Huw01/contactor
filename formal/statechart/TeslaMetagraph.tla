------------------------- MODULE TeslaMetagraph -------------------------

EXTENDS Naturals

VARIABLES
  phase,
  conn,
  contactor,
  episode,
  ctx,
  chargeCtx,
  cache,
  bindStale,
  snapVolt,
  buffered,
  replayed

vars == <<phase, conn, contactor, episode, ctx, chargeCtx, cache, bindStale, snapVolt, buffered, replayed>>

Phases   == {"Asleep", "Waking", "Parked", "Driving", "Charging"}
Episodes == {"None", "Park", "ParkCharge", "Trip"}
EpCtx    == {"None", "Pending", "Bound"}
Caches   == {"None", "Place", "PlaceWx", "Stale"}
Volts    == {"None", "Low", "High"}

BusVolt(c) == IF c = "Open" THEN "Low" ELSE "High"

TypeOK ==
  /\ phase \in Phases
  /\ conn \in {"Disconnected", "Connected"}
  /\ contactor \in {"Open", "Closed"}
  /\ episode \in Episodes
  /\ ctx \in EpCtx /\ chargeCtx \in EpCtx
  /\ (ctx = "None") <=> (episode = "None")
  /\ (chargeCtx = "None") <=> (episode # "ParkCharge")
  /\ cache \in Caches
  /\ bindStale \in BOOLEAN
  /\ snapVolt \in Volts
  /\ buffered \in BOOLEAN
  /\ replayed \in BOOLEAN

EpisodeCtxPairing ==
  /\ (ctx = "None") <=> (episode = "None")
  /\ (chargeCtx = "None") <=> (episode # "ParkCharge")

Init ==
  /\ phase = "Asleep"
  /\ conn = "Disconnected"
  /\ contactor = "Open"
  /\ episode = "None" /\ ctx = "None" /\ chargeCtx = "None"
  /\ cache = "None" /\ bindStale = FALSE
  /\ snapVolt = "None"
  /\ buffered = FALSE
  /\ replayed = FALSE

SeeLocation ==
  /\ phase # "Asleep" /\ conn = "Connected" /\ cache \in {"None", "Stale"}
  /\ cache' = "Place"
  /\ UNCHANGED <<phase, conn, contactor, episode, ctx, chargeCtx, bindStale, snapVolt, buffered, replayed>>

CacheWeather ==
  /\ conn = "Connected" /\ cache = "Place"
  /\ cache' = "PlaceWx"
  /\ UNCHANGED <<phase, conn, contactor, episode, ctx, chargeCtx, bindStale, snapVolt, buffered, replayed>>

BindContext ==
  /\ conn = "Connected" /\ cache = "PlaceWx"
  /\ "Pending" \in {ctx, chargeCtx}
  /\ ctx' = (IF ctx = "Pending" THEN "Bound" ELSE ctx)
  /\ chargeCtx' = (IF chargeCtx = "Pending" THEN "Bound" ELSE chargeCtx)
  /\ bindStale' = (bindStale \/ cache # "PlaceWx")
  /\ UNCHANGED <<phase, conn, contactor, episode, cache, snapVolt, buffered, replayed>>

CarWakes ==
  /\ phase = "Asleep"
  /\ phase' = "Waking"
  /\ UNCHANGED <<conn, contactor, episode, ctx, chargeCtx, cache, bindStale, snapVolt, buffered, replayed>>

LinkComes ==
  /\ phase # "Asleep" /\ conn = "Disconnected"
  /\ conn' = "Connected"
  /\ UNCHANGED <<phase, contactor, episode, ctx, chargeCtx, cache, bindStale, snapVolt, buffered, replayed>>

LinkDrops ==
  /\ phase # "Asleep" /\ conn = "Connected"
  /\ conn' = "Disconnected"
  /\ buffered' = TRUE
  /\ UNCHANGED <<phase, contactor, episode, ctx, chargeCtx, cache, bindStale, snapVolt, replayed>>

ReplayBufferedFrames ==
  /\ conn = "Connected" /\ buffered
  /\ buffered' = FALSE
  /\ replayed' = TRUE
  /\ UNCHANGED <<phase, conn, contactor, episode, ctx, chargeCtx, cache, bindStale, snapVolt>>

TakeSnapshot ==
  /\ phase \in {"Parked", "Driving", "Charging"} /\ conn = "Connected"
  /\ BusVolt(contactor) = "High"
  /\ snapVolt' = BusVolt(contactor)
  /\ UNCHANGED <<phase, conn, contactor, episode, ctx, chargeCtx, cache, bindStale, buffered, replayed>>

ContactorsClose ==
  /\ phase = "Waking" /\ conn = "Connected"
  /\ phase' = "Parked"
  /\ contactor' = "Closed"
  /\ episode' = (IF episode = "None" THEN "Park" ELSE episode)
  /\ ctx' = (IF episode = "None" THEN "Pending" ELSE ctx)
  /\ UNCHANGED <<conn, chargeCtx, cache, bindStale, snapVolt, buffered, replayed>>

DriverStartsDriving ==
  /\ conn = "Connected"
  /\ phase \in {"Parked", "Charging"}
  /\ phase' = "Driving"
  /\ episode' = "Trip"
  /\ ctx' = "Pending"
  /\ chargeCtx' = "None"
  /\ UNCHANGED <<conn, contactor, cache, bindStale, snapVolt, buffered, replayed>>

ColdStartTrip ==
  /\ phase = "Waking" /\ episode = "None" /\ conn = "Connected"
  /\ phase' = "Driving"
  /\ contactor' = "Closed"
  /\ episode' = "Trip"
  /\ ctx' = "Pending"
  /\ UNCHANGED <<conn, chargeCtx, cache, bindStale, snapVolt, buffered, replayed>>

DriverParks ==
  /\ phase = "Driving" /\ conn = "Connected"
  /\ phase' = "Parked"
  /\ episode' = "Park"
  /\ ctx' = "Pending"
  /\ cache' = (IF cache = "None" THEN "None" ELSE "Stale")
  /\ UNCHANGED <<conn, contactor, chargeCtx, bindStale, snapVolt, buffered, replayed>>

ChargingStarts ==
  /\ phase = "Parked" /\ conn = "Connected" /\ episode = "Park"
  /\ phase' = "Charging"
  /\ episode' = "ParkCharge"
  /\ chargeCtx' = "Pending"
  /\ UNCHANGED <<conn, contactor, ctx, cache, bindStale, snapVolt, buffered, replayed>>

ChargingEnds ==
  /\ phase = "Charging" /\ conn = "Connected"
  /\ phase' = "Parked"
  /\ episode' = "Park"
  /\ chargeCtx' = "None"
  /\ UNCHANGED <<conn, contactor, ctx, cache, bindStale, snapVolt, buffered, replayed>>

RepeatedChargeFrame ==
  /\ phase = "Charging"
  /\ UNCHANGED vars

ChargeFrameWhileNotParked ==
  /\ phase \in {"Asleep", "Waking", "Driving"}
  /\ UNCHANGED vars

CarFallsAsleep ==
  /\ phase = "Parked" /\ conn = "Connected" /\ ~buffered
  /\ phase' = "Asleep"
  /\ contactor' = "Open"
  /\ conn' = "Disconnected"
  /\ UNCHANGED <<episode, ctx, chargeCtx, cache, bindStale, snapVolt, buffered, replayed>>

Next ==
  \/ CarWakes \/ LinkComes \/ LinkDrops \/ ReplayBufferedFrames
  \/ TakeSnapshot \/ ContactorsClose
  \/ SeeLocation \/ CacheWeather \/ BindContext
  \/ DriverStartsDriving \/ ColdStartTrip \/ DriverParks
  \/ ChargingStarts \/ ChargingEnds \/ RepeatedChargeFrame
  \/ ChargeFrameWhileNotParked
  \/ CarFallsAsleep

Spec == Init /\ [][Next]_vars

ValidOpenEpisodes ==
  /\ episode \in Episodes
  /\ (phase = "Driving" => episode = "Trip")
  /\ (episode = "Trip" => phase = "Driving")

EpisodeMatchesPhase ==
  CASE phase = "Driving"  -> episode = "Trip"
    [] phase = "Charging" -> episode = "ParkCharge"
    [] phase = "Parked"   -> episode = "Park"
    [] OTHER              -> episode \in {"None", "Park"}

NoStaleContactorVoltage == snapVolt # "Low"

EpisodeContextValid == ~bindStale

ContactorMatchesPhase ==
  contactor = (IF phase \in {"Asleep", "Waking"} THEN "Open" ELSE "Closed")

NoSleepWithBuffer == phase = "Asleep" => ~buffered

BoundIsTerminal ==
  [][/\ (ctx = "Bound" /\ (episode = "Trip") = (episode' = "Trip")) => ctx' = "Bound"
     /\ (chargeCtx = "Bound" /\ episode' = "ParkCharge") => chargeCtx' = "Bound"]_vars

NeverLinkDrop == ~buffered
NeverReplayed == ~replayed
NeverCharge == phase # "Charging"
NeverTrip == episode # "Trip"
NeverBound == ctx # "Bound" /\ chargeCtx # "Bound"
NeverSlept == ~(phase = "Asleep" /\ episode = "Park")

=========================================================================
