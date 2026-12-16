#!/usr/bin/env bash
set -euo pipefail
cd "$(git rev-parse --show-toplevel)"
JAR_URL="https://github.com/tlaplus/tlaplus/releases/download/v1.8.0/tla2tools.jar"
JAR_SHA256="23fd7a13617b05a86f2ed3de0d86776968fa1f4096bbff2f5db98190728d091d"
mkdir -p tools
sha256_file() { (sha256sum "$1" 2>/dev/null || shasum -a 256 "$1") | cut -d' ' -f1; }
if [ -f tools/tla2tools.jar ] && [ "$(sha256_file tools/tla2tools.jar)" != "$JAR_SHA256" ]; then
  echo "tools/tla2tools.jar sha256 does not match pinned v1.8.0; re-downloading" >&2
  rm -f tools/tla2tools.jar
fi
if [ ! -f tools/tla2tools.jar ]; then
  curl --retry 5 --retry-all-errors --retry-delay 2 -fsSL -o tools/tla2tools.jar.part "$JAR_URL"
  got=$(sha256_file tools/tla2tools.jar.part)
  [ "$got" = "$JAR_SHA256" ] || { rm -f tools/tla2tools.jar.part; echo "sha256 mismatch for tla2tools.jar (got $got, want $JAR_SHA256)"; exit 1; }
  mv tools/tla2tools.jar.part tools/tla2tools.jar
fi
echo "ok: tools/tla2tools.jar (v1.8.0)"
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
