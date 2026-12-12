#!/usr/bin/env bash
set -euo pipefail
cd "$(git rev-parse --show-toplevel)"
JAR_URL="https://github.com/tlaplus/tlaplus/releases/download/v1.8.0/tla2tools.jar"
JAR_SHA256="f2f243b0a8207e164e7291ef14d0c1fae7be9c7ff00f3b613a72fc407ac4e22a"
mkdir -p tools
if [ ! -f tools/tla2tools.jar ]; then
  curl -fsSL -o tools/tla2tools.jar.part "$JAR_URL"
  got=$( (sha256sum tools/tla2tools.jar.part 2>/dev/null || shasum -a 256 tools/tla2tools.jar.part) | cut -d' ' -f1)
  [ "$got" = "$JAR_SHA256" ] || { rm -f tools/tla2tools.jar.part; echo "sha256 mismatch for tla2tools.jar (got $got)"; exit 1; }
  mv tools/tla2tools.jar.part tools/tla2tools.jar
fi
echo "ok: tools/tla2tools.jar"
if [ "${1:-}" = "--with-jdk" ] && [ ! -x tools/jdk/bin/java ]; then
  case "$(uname -s)" in Darwin) os=mac;; Linux) os=linux;; *) echo "unsupported OS for --with-jdk"; exit 1;; esac
  case "$(uname -m)" in arm64|aarch64) arch=aarch64;; x86_64) arch=x64;; *) echo "unsupported CPU"; exit 1;; esac
  curl -fsSL -o tools/jdk.tgz "https://api.adoptium.net/v3/binary/latest/21/ga/$os/$arch/jdk/hotspot/normal/eclipse"
  rm -rf tools/jdk tools/jdk-extract; mkdir tools/jdk-extract; tar -xzf tools/jdk.tgz -C tools/jdk-extract; rm tools/jdk.tgz
  home=$(dirname "$(dirname "$(find tools/jdk-extract -path '*/bin/java' | head -1)")")
  mv "$home" tools/jdk; rm -rf tools/jdk-extract
  echo "ok: tools/jdk (Temurin 21)"
fi
command -v java >/dev/null || [ -x tools/jdk/bin/java ] || echo "note: no Java found. Re-run with --with-jdk or install Java 17+."
