export const GATE = {
  open_contactor_bus: "Contactors still open, so this voltage is the vehicle-side bus, not the pack.",
  ramping_bus: "Bus voltage was still ramping.",
  heater_on: "Battery heater was on, so this sample stays out of the clean average.",
  hvac_active: "Climate was running.",
  defrost_on: "Defrost was on.",
  brake_applied: "Brake was applied.",
  sentry_on: "Sentry was on.",
  not_steady_state: "The car was not at a steady cruise.",
  charge_frame_while_not_parked: "A charge frame arrived while the car was not parked.",
  resend_duplicate: "Repeat of a frame already stored.",
  stale_frame: "The frame was older than the freshness gate allows.",
};

export const VERDICT = {
  below_usual: "under the usual",
  above_usual: "over the usual",
  typical: "in line with the usual",
  thin_baseline: "thin baseline",
  no_baseline: "no baseline yet",
};

export const WHY = {
  trace: {
    title: "Why the route has no map",
    body: "The line is east and north in metres from the drive detail (x_m, y_m). The server drops the first and last 500 m and does not send latitude or longitude on this trace. A dot is a published sample.",
  },
  speed: {
    title: "Why speed and power say calculated",
    wiki: "pitot-aero-heater-bias",
    wikiTitle: "Pitot-tube aerodynamics and the heater bias",
    body: "Dash speed (v_dash_ms) and wheel power (p_wheel_w) are in the drive's calculated columns. The cursor snaps to a published sample. Slowing between two samples is the change in that dash speed over the gap. It is not a published hard-brake event unless the server listed one.",
  },
  brake: {
    title: "What counts as a hard brake",
    wiki: "cold-regen-thermal",
    wikiTitle: "Cold regen",
    body: "A published hard brake is a deceleration at or below −3.5 m/s² from successive speed samples, inside the kept trace. A glitch near −21.4 m/s² is dropped and is not shown as braking. An empty event list means this drive did not cross that line.",
  },
  soc: {
    title: "Why state of charge is not a voltage",
    wiki: "lfp-top-balance",
    wikiTitle: "LFP top balance",
    body: "An LFP cell's open-circuit voltage is nearly flat from about 20% to 90% state of charge, so the BMS counts amp-hours instead of reading a voltage. This curve is the soc_pct series shipped with the drive.",
  },
  pack: {
    title: "Why PackVoltage sometimes is not the pack",
    wiki: "hv-contactor-precharge",
    wikiTitle: "HV contactor and precharge",
    body: "With the contactors open, PackVoltage reads the vehicle-side DC link, about 60 V on wake, not the pack. A sample is kept only when the bus is closed and nominal. Hollow points were rejected, and the reason is the gate's own.",
  },
  energy: {
    title: "Where the kilowatt-hours come from",
    wiki: "quantization-noise-folding",
    wikiTitle: "Quantization, noise and folding",
    body: "Each energy figure keeps the source string the API sent. energy_remaining is the pack counter. pack_integral is power integrated when that counter is missing. reported and calculated describe the charge counter. A missing source stays unlabeled.",
  },
  wh: {
    title: "Why the same kilometres can cost more",
    wiki: "pitot-aero-heater-bias",
    wikiTitle: "Pitot-tube aerodynamics and the heater bias",
    body: "Wh/km is the drive's energy divided by its distance, and it is withheld under 1 km. Cold, dense air and cabin heat raise pack power at the same speed. The usual figure is the median of the other drives on file. The comparison note is the server's.",
  },
  spread: {
    title: "What cell spread is",
    wiki: "lfp-top-balance",
    wikiTitle: "LFP top balance",
    body: "Spread is the gap between the highest and lowest brick voltage, in millivolts. Only points the server marked gate_ok are drawn. The baseline is a separate published reference. This view does not add a health grade on top of those two numbers.",
  },
  charge: {
    title: "Why some charge samples are hollow",
    wiki: "cold-regen-thermal",
    wikiTitle: "Cold regen",
    body: "Hollow points were rejected by the charge gate. Heater-on samples stay in the raw average and drop out of the clean average. Preheat energy, when the session includes it, is pack heat used before the charge current settles.",
  },
  dashcam: {
    title: "Why the clip stays on this device",
    body: "The dashcam module reads SEI telemetry from an MP4 in this browser. Nothing is uploaded. A parked clip may contain no SEI, and the table is only what the parser returns.",
  },
  model: {
    title: "What the spinning car is",
    body: "This is the lab's vehicle model, the same scene as the home view. It does not play the drive. The path for a drive is the metre trace, and the 3D ride opens in Ride Replay.",
  },
};
