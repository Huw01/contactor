#!/bin/sh
REPO="${REPO:-$(git -C "$(dirname "$0")" rev-parse --show-toplevel)}"
. "$REPO/scripts/tla-env.sh" || exit 2
CLI="${STATECHART_CLI:-statechart}"
command -v "$CLI" >/dev/null 2>&1 || { echo "regen: '$CLI' CLI not found (set STATECHART_CLI=/path/to/statechart). Model checking alone: scripts/verify-tla.sh --only statechart" >&2; exit 2; }
rm -rf "$REPO/formal/statechart/out"
TLA2TOOLS="$JAR" "$CLI" "$REPO/formal/statechart/TeslaMetagraph.tla" --config "$REPO/formal/statechart/TeslaMetagraph.cfg" --view "$REPO/formal/statechart/TeslaMetagraph.view.mjs" --out "$REPO/formal/statechart/out"
