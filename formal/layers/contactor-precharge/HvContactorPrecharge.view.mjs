export const title = "Model Y HV contactor / precharge sub-chart (refines Contactor)";

const hv = {
  Open: "Contactors open",
  PrechargeActive: "Precharging",
  MainClosed: "Main contactors closed",
  ActiveLoad: "Driving or charging load",
  Opening: "Opening at sleep",
  PrechargeTimeout: "Precharge timeout fault",
  WeldFault: "Contactor weld fault",
};
const band = { Collapsed: "bus under 200 V", Ramping: "bus 200-330 V", Nominal: "bus 330 V+" };

export const state = (v) => hv[v.hvState] + ", " + band[v.bus];

export const group = (v) => v.hvState;

export const colors = {
  Open: "tan",
  PrechargeActive: "yellow",
  MainClosed: "blue",
  ActiveLoad: "teal",
  Opening: "orange",
  PrechargeTimeout: "purple",
  WeldFault: "pink",
};

export const step = (action, from, to) => {
  switch (action) {
    case "PrechargeStart": return "car wakes and wants HV: precharge relay closes";
    case "BusRamp": return "DC link charges through the precharge resistor";
    case "PrechargeTimesOut": return "bus misses 330 V in the precharge window";
    case "BusBleed": return "DC link bleeds down through the discharge resistor";
    case "TimeoutReset": return "BMS clears the timeout, ready to retry";
    case "HContactorsClose": return "main contactors close at 330 V+ (parked episode opens)";
    case "HDriverStartsDriving": return "you shift into Drive: inverter load";
    case "HChargingStarts": return "charge starts: charger load";
    case "HDriverParks": return "you shift into Park: load drops to aux";
    case "HChargingEnds": return "charge ends: load drops to aux";
    case "HCarFallsAsleep": return "car falls asleep: load shed, open command";
    case "OpeningDone": return "contactors open";
    case "WeldDetected": return "weld check fails: a contactor stays conducting";
    case "WeldCleared": return "service / BMS clear-fault";
    default: return null;
  }
};
