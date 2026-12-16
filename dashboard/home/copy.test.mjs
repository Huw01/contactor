import { kwh1, kw1, placeLine, tilesNote } from "./copy.js";

function assert(cond, msg) {
  if (!cond) throw new Error(msg);
}

assert(placeLine(null) === "No location yet", "missing car");
assert(placeLine({}) === "No location yet", "no fix");
assert(placeLine({ location: null }) === "No location yet", "null location");
assert(placeLine({ location: { lat: 1, lon: 2 } }) === "Location known", "fix without a name");
assert(!placeLine({ location: { lat: 1, lon: 2 } }).match(/\d/), "kicker has no coordinates");
assert(placeLine({ location: { label: "Home (demo)", lat: 1, lon: 2 } }) === "Home (demo)", "named place");
assert(tilesNote(false, false) === "Map tiles not installed: contactor tiles fetch", "tiles missing");
assert(tilesNote(true, false) === "", "tiles ready");
assert(tilesNote(false, true) === "Location hidden", "hidden");
assert(kw1(164.86) === "164.9 kW", "kW rounds to one decimal");
assert(kwh1(33.85) === "33.9 kWh", "kWh rounds to one decimal");
assert(kw1(null) === "—", "missing kW");
console.log("home copy: PASS");
