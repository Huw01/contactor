export const title = "Fleet telemetry episode statechart";

const phaseName = {
  Asleep: "Car asleep",
  Waking: "Car waking, HV bus still ~60 V",
  Parked: "Parked",
  Driving: "Driving",
  Charging: "Charging",
};

export const state = (v) => phaseName[v.phase] + (v.conn === "Connected" ? "" : v.phase === "Asleep" ? "" : ", link down");

export const group = (v) => v.phase;

export const colors = {
  Asleep: "tan",
  Waking: "yellow",
  Parked: "blue",
  Driving: "teal",
  Charging: "orange",
};

export const step = (action, from, to) => {
  switch (action) {
    case "CarWakes": return "you open the app or the car wakes";
    case "CarFallsAsleep": return "the car falls asleep, parked episode stays open";
    case "ContactorsClose": return "contactors close, parked episode opens or resumes";
    case "DriverStartsDriving": return "you shift into Drive [trip opens; a charge, if one is open, is dropped]";
    case "ColdStartTrip": return "you shift into Drive with no episode open yet";
    case "RepeatedChargeFrame": return "another charging frame while already charging";
    case "DriverParks": return "you shift into Park [trip closes, parked episode opens]";
    case "ChargingStarts": return "you plug in and charge starts [charge session opens during the parked episode, which stays open]";
    case "ChargingEnds": return "charge completes or unplugs [charge session closes, parked episode stays open]";
    case "LinkDrops": return "the cellular link drops";
    case "LinkComes": return "the car reconnects";
    default: return null;
  }
};
