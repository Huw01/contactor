#!/usr/bin/env bash
set -euo pipefail
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
home="$(cd "$here/../.." && pwd)"
data="${CONTACTOR_DATA_DIR:?set CONTACTOR_DATA_DIR to a directory OUTSIDE this git checkout}"
case "$data" in "$home"|"$home"/*) echo "refusing: data dir is inside the repo" >&2; exit 1;; esac
bin="${CONTACTOR_BIN:-$home/engine/target/release/contactor}"
out="$HOME/Library/LaunchAgents"
mkdir -p "$data/logs" "$out"; chmod 700 "$data"
for n in engine dashboard; do
  sed -e "s|@CONTACTOR_HOME@|$home|g" -e "s|@CONTACTOR_DATA_DIR@|$data|g" -e "s|@CONTACTOR_BIN@|$bin|g" \
    "$here/com.contactor.$n.plist.template" > "$out/com.contactor.$n.plist"
  plutil -lint "$out/com.contactor.$n.plist"
  echo "launchctl bootstrap gui/$(id -u) $out/com.contactor.$n.plist"
done
