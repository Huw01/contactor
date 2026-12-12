_find_java() {
  for _c in "${JAVA:-}" "$REPO/tools/jdk/bin/java" "${JAVA_HOME:+$JAVA_HOME/bin/java}" "$(command -v java 2>/dev/null)"; do
    if [ -n "$_c" ] && { [ -x "$_c" ] || command -v "$_c" >/dev/null 2>&1; }; then echo "$_c"; return 0; fi
  done; return 1
}
_find_jar() {
  for _c in "${TLA2TOOLS_JAR:-}" "${TLA2TOOLS:-}" "$REPO/tools/tla2tools.jar" "$HOME/.tla/tla2tools.jar" /usr/share/java/tla2tools.jar /opt/tla/tla2tools.jar; do
    if [ -n "$_c" ] && [ -f "$_c" ]; then echo "$_c"; return 0; fi
  done; return 1
}
if ! JAVA="$(_find_java)"; then
  echo "tla-env: no Java found. Fix: sudo apt-get install -y default-jre-headless   (macOS: brew install openjdk; or set JAVA=/path/to/java)" >&2; exit 2
fi
if ! JAR="$(_find_jar)"; then
  echo "tla-env: tla2tools.jar not found. Fix: mkdir -p \"$REPO/tools\" && curl -fL -o \"$REPO/tools/tla2tools.jar\" https://github.com/tlaplus/tlaplus/releases/latest/download/tla2tools.jar   (or set TLA2TOOLS_JAR=/path/to/tla2tools.jar)" >&2; exit 2
fi
export JAVA JAR
