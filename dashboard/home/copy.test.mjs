import { kwh1, kw1, placeLine, socArrow, socBarStyle, socLabeled, tilesNote } from "./copy.js";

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
assert(socArrow(40, 80) === "40→80", "soc pair");
assert(socArrow(0, 80) === "0→80", "soc from empty");
assert(socArrow(40, 0) === "40→0", "soc to empty");
assert(socArrow(40, null) === "40→—", "open charge keeps the start");
assert(socArrow(null, 80) == null, "missing start");
assert(socLabeled(40, null) === "40%→—", "labeled open charge");
assert(socLabeled(40, 80) === "40→80%", "labeled pair");
assert(socLabeled(null, 80) === "", "labeled missing start");
assert(socBarStyle(40, null) === "", "bar hides an open end");
assert(socBarStyle(0, 80) === "left:0%;width:80%", "bar from zero");
assert(socBarStyle(20, 80) === "left:20%;width:60%", "bar span");
console.log("home copy: PASS");
