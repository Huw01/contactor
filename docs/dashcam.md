# Dashcam clip import

`dashcam/` parses the per-frame telemetry Tesla embeds in dashcam MP4s. The library takes `&[u8]` and does not read the filesystem or the network. The `contactor dashcam` subcommand is a local file wrapper around that library. `/dashcam` runs the same parser in the browser through the `wasm32-unknown-unknown` build.

Spec source: the public notes in [teslamotors/dashcam](https://github.com/teslamotors/dashcam) (`README.md`, `dashcam.proto`). That repository has no license, so this crate does not copy its code. SEI framing follows the reference decoder described in `sei_extractor.py`: NAL type 6, payload type 5, a run of `0x42` starting at index 3, then `0x69`, protobuf at `nal[i+1 .. len-1]` after emulation-prevention bytes (`0x03` after two `0x00`) are removed. `lengthSizeMinusOne` comes from `moov/trak/mdia/minf/stbl/stsd/avc1/avcC` when that box is present, otherwise 4.

## Requirements

The only copy of Tesla's firmware requirement is `NO_SEI_EXPLANATION` in `dashcam/src/error.rs`: SEI is present on firmware 2025.44.25 or later and HW3 or newer, and a clip recorded while parked may have none. `parse` returns `no_sei_metadata` with that string. `/dashcam` shows the same string. A SEI NAL that does not match the framing, or whose protobuf does not decode, is skipped.

## Measured and calculated

Decoded protobuf fields are **measured** (as reported by the car). Anything this crate derives is **calculated**. JSON carries a `schema.fields` list with `source` (`measured` or `calculated`), `unit`, and `formula` or `note`. CSV repeats the same lines as `#` comments above the header.

| Column | Source | Unit | Formula or note |
|---|---|---|---|
| `version`, `frame_seq_no`, blinkers, `brake_applied` | measured | 1 | as reported |
| `gear_state` | measured | 1 | 0 park, 1 drive, 2 reverse, 3 neutral; any other integer is kept |
| `autopilot_state` | measured | 1 | 0 none, 1 self_driving, 2 autosteer, 3 tacc; any other integer is kept |
| `vehicle_speed_mps` | measured | m/s | as reported |
| `accelerator_pedal_position` | measured | unspecified by spec | scale and range are unspecified by spec |
| `steering_wheel_angle` | measured | unspecified by spec | sign convention is unspecified by spec |
| `latitude_deg`, `longitude_deg`, `heading_deg` | measured | deg | as reported |
| `linear_acceleration_mps2_x`, `_y`, `_z` | measured | m/s^2 | axis frame is unspecified by spec |
| `nal_type` | measured | 1 | H.264 nal_unit_type |
| `index` | calculated | 1 | zero-based order of IDR and slice NALs |
| `idr` | calculated | 1 | `nal_type == 5` |
| `t_s` | calculated | s | sum of preceding `stts` sample deltas / `mdhd` timescale |
| `dt_s` | calculated | s | this frame's `stts` sample delta / `mdhd` timescale |
| `speed_kmh` | calculated | km/h | `vehicle_speed_mps * 3.6` |
| `distance_m` | calculated | m | sum over preceding frames of `vehicle_speed_mps * dt_s` |

`duration_s` on the video object is `mdhd` duration / timescale when that duration is non-zero (`duration_source: "mdhd"`). Otherwise it is the sum of `stts` entries / timescale (`"stts"`).

proto3 does not distinguish an absent field from the zero value. A missing gear is `park`, a missing autopilot state is `none`, and missing numbers are `0`. A frame with no SEI leaves the measured cells empty (JSON `null`) instead of inventing those zeros. A frame with no SEI contributes 0 to `distance_m`. A non-finite speed does not advance that sum.

## Privacy

Clips can contain GPS, faces, and plates. Parsing stays on the machine that has the file: the CLI reads a local path, and `/dashcam` parses the bytes in the browser. Do not commit a real clip, a real coordinate, a VIN, or an export. `*.mp4` and `dashcam-export/` are gitignored. Tests build synthetic MP4s in memory (null-island `0.0` coordinates, speeds under 100 km/h).

## Run

```bash
contactor dashcam clip.mp4 --format json
contactor dashcam clip.mp4 other.mp4 --format csv --out dashcam-export/clips.csv
make dashcam-wasm
```

JSON is the default. Several files become one document with a `clips` array. Exit 0 includes a clip that simply has no SEI. Exit 1 is a read or container error. Exit 2 is usage.

The browser page is `contactor serve`, then open `/dashcam`, and drop an MP4. It shows the row count and a short table (`#`, `t_s`, gear, m/s, km/h, brake, autopilot). It does not play the video and it does not write CSV. `latitude_deg` and `longitude_deg` stay in the CLI JSON and CSV only.

## Bounds and ambiguities

- One `stts` sample is consumed per IDR (type 5) or non-IDR slice (type 1). `stts` is defined per access unit. A real clip that puts more than one slice in a sample would step the clock once per slice.
- Presentation time starts at 0. Composition offsets and edit lists are not part of the cited SEI notes, so they are not applied.
- This crate requires at least one `0x42` before `0x69`. A literal reading of the reference loop's `i > 2` check would also accept a `0x69` at index 3 with no `0x42`, because every index that loop visits is already greater than 2.
- Emulation prevention is removed from the protobuf slice only, after the `0x42` / `0x69` scan.
- The `0x42` scan stops after 4096 bytes, and a protobuf slice over 64 KiB is skipped. Those are safety bounds, not part of the spec.
- At most 50,000 frames and 10,000 boxes per container. An `stts` table is read up to 8,192 entries; a longer table marks the clip truncated. The CLI refuses a file over 1 GiB. A declared box or NAL length past the end of the buffer is an error or a truncated clip; it is not allocated.
- When several SEI NALs precede one frame, the last one that decodes is kept. A malformed SEI does not discard an earlier good one.
