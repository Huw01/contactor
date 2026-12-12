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
  buffered

vars == <<phase, conn, contactor, episode, ctx, chargeCtx, cache, bindStale, snapVolt, buffered>>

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

Init ==
  /\ phase = "Asleep"
  /\ conn = "Disconnected"
  /\ contactor = "Open"
  /\ episode = "None" /\ ctx = "None" /\ chargeCtx = "None"
  /\ cache = "None" /\ bindStale = FALSE
  /\ snapVolt = "None"
  /\ buffered = FALSE

SeeLocation ==
  /\ phase # "Asleep" /\ conn = "Connected" /\ cache \in {"None", "Stale"}
  /\ cache' = "Place"
  /\ UNCHANGED <<phase, conn, contactor, episode, ctx, chargeCtx, bindStale, snapVolt, buffered>>

CacheWeather ==
  /\ conn = "Connected" /\ cache = "Place"
  /\ cache' = "PlaceWx"
  /\ UNCHANGED <<phase, conn, contactor, episode, ctx, chargeCtx, bindStale, snapVolt, buffered>>

BindContext ==
  /\ conn = "Connected" /\ cache = "PlaceWx"
  /\ "Pending" \in {ctx, chargeCtx}
  /\ ctx' = (IF ctx = "Pending" THEN "Bound" ELSE ctx)
  /\ chargeCtx' = (IF chargeCtx = "Pending" THEN "Bound" ELSE chargeCtx)
  /\ bindStale' = (bindStale \/ cache # "PlaceWx")
  /\ UNCHANGED <<phase, conn, contactor, episode, cache, snapVolt, buffered>>

CarWakes ==
  /\ phase = "Asleep"
  /\ phase' = "Waking"
  /\ UNCHANGED <<conn, contactor, episode, ctx, chargeCtx, cache, bindStale, snapVolt, buffered>>

LinkComes ==
  /\ phase # "Asleep" /\ conn = "Disconnected"
  /\ conn' = "Connected"
  /\ UNCHANGED <<phase, contactor, episode, ctx, chargeCtx, cache, bindStale, snapVolt, buffered>>

LinkDrops ==
  /\ phase # "Asleep" /\ conn = "Connected"
  /\ conn' = "Disconnected"
  /\ buffered' = TRUE
  /\ UNCHANGED <<phase, contactor, episode, ctx, chargeCtx, cache, bindStale, snapVolt>>

ReplayBufferedFrames ==
  /\ conn = "Connected" /\ buffered
  /\ buffered' = FALSE
  /\ UNCHANGED <<phase, conn, contactor, episode, ctx, chargeCtx, cache, bindStale, snapVolt>>

TakeSnapshot ==
  /\ phase \in {"Parked", "Driving", "Charging"} /\ conn = "Connected"
  /\ BusVolt(contactor) = "High"
  /\ snapVolt' = BusVolt(contactor)
  /\ UNCHANGED <<phase, conn, contactor, episode, ctx, chargeCtx, cache, bindStale, buffered>>

ContactorsClose ==
  /\ phase = "Waking" /\ conn = "Connected"
  /\ phase' = "Parked"
  /\ contactor' = "Closed"
  /\ episode' = (IF episode = "None" THEN "Park" ELSE episode)
  /\ ctx' = (IF episode = "None" THEN "Pending" ELSE ctx)
  /\ UNCHANGED <<conn, chargeCtx, cache, bindStale, snapVolt, buffered>>

DriverStartsDriving ==
  /\ phase = "Parked" /\ conn = "Connected"
  /\ phase' = "Driving"
  /\ episode' = "Trip"
  /\ ctx' = "Pending"
  /\ chargeCtx' = "None"
  /\ UNCHANGED <<conn, contactor, cache, bindStale, snapVolt, buffered>>

DriverParks ==
  /\ phase = "Driving" /\ conn = "Connected"
  /\ phase' = "Parked"
  /\ episode' = "Park"
  /\ ctx' = "Pending"
  /\ cache' = (IF cache = "None" THEN "None" ELSE "Stale")
  /\ UNCHANGED <<conn, contactor, chargeCtx, bindStale, snapVolt, buffered>>

ChargingStarts ==
  /\ phase = "Parked" /\ conn = "Connected" /\ episode = "Park"
  /\ phase' = "Charging"
  /\ episode' = "ParkCharge"
  /\ chargeCtx' = "Pending"
  /\ UNCHANGED <<conn, contactor, ctx, cache, bindStale, snapVolt, buffered>>

ChargingEnds ==
  /\ phase = "Charging" /\ conn = "Connected"
  /\ phase' = "Parked"
  /\ episode' = "Park"
  /\ chargeCtx' = "None"
  /\ UNCHANGED <<conn, contactor, ctx, cache, bindStale, snapVolt, buffered>>

ChargeFrameWhileNotParked ==
  /\ phase \in {"Asleep", "Waking", "Driving"}
  /\ UNCHANGED vars

CarFallsAsleep ==
  /\ phase = "Parked" /\ conn = "Connected" /\ ~buffered
  /\ phase' = "Asleep"
  /\ contactor' = "Open"
  /\ conn' = "Disconnected"
  /\ UNCHANGED <<episode, ctx, chargeCtx, cache, bindStale, snapVolt, buffered>>

Next ==
  \/ CarWakes \/ LinkComes \/ LinkDrops \/ ReplayBufferedFrames
  \/ TakeSnapshot \/ ContactorsClose
  \/ SeeLocation \/ CacheWeather \/ BindContext
  \/ DriverStartsDriving \/ DriverParks \/ ChargingStarts \/ ChargingEnds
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

BoundIsTerminal ==
  [][/\ (ctx = "Bound" /\ (episode = "Trip") = (episode' = "Trip")) => ctx' = "Bound"
     /\ (chargeCtx = "Bound" /\ episode' = "ParkCharge") => chargeCtx' = "Bound"]_vars

=========================================================================
