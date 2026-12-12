#!/usr/bin/env bash
set -u
export LC_ALL=C

usage() {
  cat <<'USAGE'
usage: privacy-guard.sh [--staged | --all [--history]] [--no-personal|--public-only] [--fail-on CRITICAL|HIGH|MEDIUM] [--tsv FILE] [--quiet]
exit: 0 clean, 1 findings at/above --fail-on, 2 config error
USAGE
}

MODE=staged; HISTORY=0; PERSONAL=1; FAIL_ON=MEDIUM; TSV=""; QUIET=0
while [ $# -gt 0 ]; do
  case "$1" in
    --staged) MODE=staged ;;
    --all) MODE=all ;;
    --history) HISTORY=1 ;;
    --no-personal|--public-only) PERSONAL=0 ;;
    --fail-on) shift; FAIL_ON="$1" ;;
    --tsv) shift; TSV="$1" ;;
    --quiet|-q) QUIET=1 ;;
    -h|--help) usage; exit 0 ;;
    *) echo "privacy-guard: unknown option $1" >&2; exit 2 ;;
  esac; shift
done

ROOT=$(git rev-parse --show-toplevel 2>/dev/null) || { echo "privacy-guard: not inside a git repo" >&2; exit 2; }
cd "$ROOT" || exit 2
ALLOW=${PRIVACY_ALLOWLIST:-.privacy-allowlist}
TMP=$(mktemp -d "${TMPDIR:-/tmp}/privguard.XXXXXX") || exit 2
trap 'rm -rf "$TMP"' EXIT
RAW=$TMP/raw; LABELS=$TMP/labels; TEXTS=$TMP/texts; RULES=$TMP/rules
: > "$RAW"; : > "$LABELS"; : > "$TEXTS"; : > "$RULES"

is_self() { case "$1" in scripts/privacy-guard.sh|scripts/install-hooks.sh|.privacy-allowlist|.githooks/*|.github/workflows/privacy-ci.yml) return 0;; esac; return 1; }

rank() { case "$1" in CRITICAL) echo 4;; HIGH) echo 3;; MEDIUM) echo 2;; *) echo 1;; esac; }
emit() { printf '%s\t%s\t%s\t%s\n' "$1" "$2" "$3" "$4" >> "$RAW"; }
rule() { printf '%s\t%s\t%s\t%s\n' "$1" "$2" "$3" "$4" >> "$RULES"; }

sha256() { if command -v sha256sum >/dev/null 2>&1; then sha256sum | cut -d' ' -f1; else shasum -a 256 | cut -d' ' -f1; fi; }

cat > "$TMP/join.awk" <<'AWK'
BEGIN { nh = split(H, hs, " ") }
FNR == NR { lab[FNR] = $0; next }
{
  i = index($0, ":"); n = substr($0, 1, i - 1) + 0; tok = substr($0, i + 1)
  if (M == "l") { for (k = 1; k <= nh; k++) if (index(tok, hs[k])) next }
  if (T == "a") gsub(/^[^A-Za-z0-9]+|[^A-Za-z0-9]+$/, "", tok)
  else gsub(/^[ \t"'(),;:=<>\[\]{}]+|[ \t"'(),;:=<>\[\]{}]+$/, "", tok)
  if (I == "VIN-LABELLED" && length(tok) > 17) tok = substr(tok, length(tok) - 16)
  if (I == "REAL-TELEMETRY-FLOAT" && tok ~ /99999|00000/) next
  gsub(/\t/, " ", tok)
  if (length(tok) > 90) tok = substr(tok, 1, 90) "..."
  printf "%s\t%s\t%s\t%s\n", S, I, lab[n], tok
}
AWK
cat > "$TMP/hist.awk" <<'AWK'
/^@@C / { c = $2; next }
/^\+\+\+ b\// { f = substr($0, 7); skip = (f ~ SELF); next }
/^\+\+\+ / { f = ""; skip = 1; next }
/^@@ -/ { match($0, /\+[0-9]+/); ln = substr($0, RSTART + 1, RLENGTH - 1) + 0; next }
/^\+/ { if (!skip) { print f ":" ln "@" c >> L; print substr($0, 2) >> T }; ln++; next }
AWK

VINWMI='(5YJ|7SA|7G2|XP7|LRW|SFZ|LC0|LJ1)'
rule CRITICAL VIN-TESLA a "(^|[^A-Za-z0-9])${VINWMI}[A-HJ-NPR-Z0-9]{14}([^A-Za-z0-9]|$)"
rule CRITICAL VIN-LABELLED ia "(^|[^A-Za-z])vin[^A-Za-z0-9]{1,6}[A-HJ-NPR-Z0-9]{17}([^A-Za-z0-9]|$)"
rule CRITICAL PRIVATE-KEY - '-----BEGIN [A-Z ]*PRIVATE KEY-----'
rule CRITICAL TOKEN-GITHUB a '(^|[^A-Za-z0-9])(gh[pousr]_[A-Za-z0-9]{20,}|github_pat_[A-Za-z0-9_]{20,})'
rule CRITICAL TOKEN-API a '(^|[^A-Za-z0-9])(sk-[A-Za-z0-9_-]{20,}|xai-[A-Za-z0-9]{20,}|AKIA[0-9A-Z]{16}|xox[baprs]-[A-Za-z0-9-]{10,})'
rule CRITICAL TOKEN-JWT a 'eyJ[A-Za-z0-9_-]{10,}\.eyJ[A-Za-z0-9_-]{10,}\.[A-Za-z0-9_-]*'
rule CRITICAL TOKEN-BEARER - 'Bearer [A-Za-z0-9._~+/-]{20,}'
rule HIGH SECRET-ASSIGN i '(client_secret|refresh_token|access_token|api_key|apikey|password|passwd|secret)[A-Za-z_]*[^A-Za-z0-9]{1,4}[A-Za-z0-9/+_=.-]{16,}'
rule HIGH PATH-USER a '(^|[^A-Za-z0-9_/.-])/(Users|home)/[A-Za-z0-9._-]+'
rule HIGH PATH-WIN - '[A-Za-z]:\\Users\\[A-Za-z0-9._-]+'
rule HIGH PATH-AGENT a '(^|[^A-Za-z0-9_.-])/(cursor|agent-data)/[A-Za-z0-9._-]+'
rule MEDIUM PATH-WORKSPACE a '(^|[^A-Za-z0-9_.-])/workspace/[A-Za-z0-9._-]+'
rule HIGH TAILNET i '[A-Za-z0-9-]+\.ts\.net'
rule HIGH TAILSCALE-IP a '(^|[^0-9.])100\.(6[4-9]|[7-9][0-9]|1[01][0-9]|12[0-7])\.[0-9]{1,3}\.[0-9]{1,3}'
rule MEDIUM PRIVATE-IP a '(^|[^0-9.])(192\.168|10\.[0-9]{1,3}|172\.(1[6-9]|2[0-9]|3[01]))\.[0-9]{1,3}\.[0-9]{1,3}'
rule MEDIUM LAUNCHD - 'LaunchAgents|LaunchDaemons|[A-Za-z0-9.-]+\.plist'
rule HIGH EMAIL i '[A-Za-z0-9._%+-]+@[A-Za-z0-9-]+(\.[A-Za-z0-9-]+)+'
rule HIGH PHONE-QC a '(^|[^0-9])(\+?1[ .-])?\(?(450|514|579|819|438|367|873|418|581)\)?[ .-][0-9]{3}[ .-][0-9]{4}'
rule MEDIUM PHONE-GENERIC a '(^|[^0-9])\(?[2-9][0-9]{2}\)?[ .-][0-9]{3}[ .-][0-9]{4}([^0-9]|$)'
rule HIGH GPS-PAIR a '45\.[6-9][0-9]*[^0-9]{1,12}-?(73\.[7-9]|74\.[0-2])[0-9]*'
rule CRITICAL HOME-COORD ia '(home|maison|domicile)[^0-9]{0,40}45\.[6-9][0-9]*'
rule HIGH GPS-LAT-KEY ia '(lat|latitude)[^0-9-]{0,6}45\.[6-9][0-9]*'
rule HIGH GPS-LON-KEY ia '(lon|lng|longitude)[^0-9]{0,6}-(73\.[7-9]|74\.[0-2])[0-9]*'
rule MEDIUM GPS-LAT-BARE a '(^|[^0-9.])45\.[6-9][0-9]*([^0-9]|$)'
rule MEDIUM GPS-LON-BARE a '(^|[^0-9.])-(73\.[7-9]|74\.[0-2])[0-9]*'
rule HIGH PLACE-HOME i '(saint|st)[-. ]?j(e|é)r(o|ô)me|mirabel|laurentide'
rule MEDIUM PLACE-QUEBEC i 'qu(e|é)bec'
rule HIGH DATE-DELIVERY i '(nov(ember)?\.? 28(,? 2026)?|28 nov(ember)?(,? 2026)?|2026-11-28|picked up|pickup date|delivery date|delivered on)'
rule MEDIUM FINGERPRINT-FACTORY i 'giga ?berlin'
rule MEDIUM REAL-MEASUREMENT-DATE i '(dec(ember)?\.? 11([^0-9]|$)|2026-12-11)'
rule MEDIUM REAL-TELEMETRY-FLOAT a '(^|[^0-9.])[0-9]+\.[0-9]{12,}'
rule INFO REAL-TIMESTAMP - '2026-1[12]-[0-9]{2}T[0-9:+.-]+'
rule INFO REAL-EPOCH a '(^|[^0-9.])1797[0-9]{6}([^0-9]|$)'
rule INFO MACHINE-HINT i 'mac mini|tailscale|tailnet'

DL_FOUND=0
load_denylist() {
  src=$1; n=0
  while IFS= read -r line || [ -n "$line" ]; do
    case "$line" in ''|'#'*) continue;; esac
    sev=${line%% *}; re=${line#* }
    case "$sev" in CRITICAL|HIGH|MEDIUM|INFO) n=$((n+1)); rule "$sev" "PERSONAL-$(basename "$src")-$n" i "$re"; DL_FOUND=1;; esac
  done < "$src"
}
if [ "$PERSONAL" = 1 ]; then
  if [ -n "${PRIVACY_DENYLIST:-}" ]; then printf '%s\n' "$PRIVACY_DENYLIST" > "$TMP/env.denylist"; load_denylist "$TMP/env.denylist"; fi
  [ -f "${PRIVACY_DENYLIST_FILE:-.privacy-denylist.local}" ] && load_denylist "${PRIVACY_DENYLIST_FILE:-.privacy-denylist.local}"
  [ -f "${XDG_CONFIG_HOME:-$HOME/.config}/contactor/privacy-denylist" ] && load_denylist "${XDG_CONFIG_HOME:-$HOME/.config}/contactor/privacy-denylist"
  _dd=${CONTACTOR_DATA_DIR:-$HOME/.contactor}; _dd=${_dd/#\~/$HOME}
  [ -f "$_dd/privacy-denylist.txt" ] && load_denylist "$_dd/privacy-denylist.txt"
  if [ "$DL_FOUND" = 0 ]; then
    echo "privacy-guard: no personal denylist found (name/handle/employer terms are NOT in this public file)." >&2
    echo "  create ./.privacy-denylist.local (git-ignored) or \$CONTACTOR_DATA_DIR/privacy-denylist.txt, or set PRIVACY_DENYLIST; or pass --public-only to skip (weaker)." >&2
    exit 2
  fi
fi

allow_token() { [ -f "$ALLOW" ] || return 1
  awk -v r="$1" -v t="$2" '$1=="token" && ($2==r||$2=="*") && $3==t {f=1} END{exit f?0:1}' "$ALLOW"; }
allow_path() { [ -f "$ALLOW" ] || return 1
  awk -v r="$1" '$1=="path" && ($2==r||$2=="*"){print $3}' "$ALLOW" | { while IFS= read -r g; do case "$2" in $g) exit 0;; esac; done; exit 1; }; }
allow_identity() { [ -f "$ALLOW" ] || return 1
  awk -v n="$1" -v e="$2" '$1=="identity" && $2==n && $3==e {f=1} END{exit f?0:1}' "$ALLOW"; }
allow_binary() { [ -f "$ALLOW" ] || return 1
  awk -v p="$1" -v h="$2" '$1=="binary" && $2==p && $3==h {f=1} END{exit f?0:1}' "$ALLOW"; }
HOLDERS=""; [ -f "$ALLOW" ] && HOLDERS=$(awk '$1=="license-holder"{print $2}' "$ALLOW" | tr '\n' ' ')

if [ "$MODE" = staged ]; then
  git diff --cached --name-only --diff-filter=ACMR -z > "$TMP/files0"
else
  git ls-files -z > "$TMP/files0"
fi

check_path() {
  p=$1; base=${p##*/}; lower=$(printf '%s' "$p" | tr 'A-Z' 'a-z'); lb=${lower##*/}
  case "$lb" in
    .env.example|*.env.example) ;;
    .env|.env.*|*.env) emit CRITICAL FORBIDDEN-FILE "$p:0" "$base";;
  esac
  case "$lb" in
    *.db|*.sqlite|*.sqlite3|*.db-wal|*.db-shm|*.db-journal|*.pem|*.key|*.p12|*.pfx|*.pcap|*.har|*.bak|*.dump|id_rsa|id_ed25519|*.ovpn)
      emit CRITICAL FORBIDDEN-FILE "$p:0" "$base";;
  esac
  case "$p" in data/.gitkeep|logs/.gitkeep) ;; data/*|logs/*) emit HIGH DATA-DIR "$p:0" "$p";; esac
}

scan_binary() {
  p=$1; h=$(git show ":$p" | sha256)
  case "$(printf '%s' "$p" | tr 'A-Z' 'a-z')" in
    *.png|*.jpg|*.jpeg|*.webp|*.gif|*.tif|*.tiff)
      if git show ":$p" | grep -qa -e 'tEXt' -e 'iTXt' -e 'zTXt' -e 'eXIf' -e 'Exif' -e 'XML:com.adobe.xmp'; then
        emit HIGH IMAGE-METADATA "$p:0" "embedded text/EXIF/XMP chunk (strip it)"; fi
      if ! allow_binary "$p" "$h"; then emit HIGH BINARY-UNREVIEWED "$p:0" "sha256:$h (eyeball it, then add a 'binary' allowlist line)"; fi;;
    *) if ! allow_binary "$p" "$h"; then emit HIGH BINARY-UNREVIEWED "$p:0" "sha256:$h"; fi;;
  esac
}

: > "$TMP/seen"
while IFS= read -r -d '' p; do
  check_path "$p"
  git show ":$p" > "$TMP/blob" 2>/dev/null || continue
  if [ "$(tr -cd '\000' < "$TMP/blob" | wc -c | tr -d ' ')" -gt 0 ]; then scan_binary "$p"; continue; fi
  printf '%s\n' "$p" >> "$TEXTS"; printf '%s:0\n' "$p" >> "$LABELS"
  is_self "$p" && continue
  awk -v P="$p" -v L="$LABELS" -v T="$TEXTS" '{ print P ":" FNR >> L; print $0 >> T }' "$TMP/blob"
done < "$TMP/files0"

if [ "$MODE" = all ]; then
  git log --all --format='%h%x09%an%x09%ae%x09%cn%x09%ce' 2>/dev/null | while IFS="$(printf '\t')" read -r h an ae cn ce; do
    allow_identity "$an" "$ae" || emit CRITICAL IDENTITY-NOT-ALLOWED "commit:0@$h" "author $an <$ae>"
    allow_identity "$cn" "$ce" || emit CRITICAL IDENTITY-NOT-ALLOWED "commit:0@$h" "committer $cn <$ce>"
  done
  git for-each-ref --format='%(refname)%09%(taggername)%09%(taggeremail)' refs/tags 2>/dev/null | while IFS="$(printf '\t')" read -r r tn te; do
    [ -n "$tn" ] || continue; te=${te#<}; te=${te%>}
    allow_identity "$tn" "$te" || emit CRITICAL IDENTITY-NOT-ALLOWED "$r:0" "tagger $tn <$te>"
  done
  for h in $(git rev-list --all 2>/dev/null); do
    s=$(git log -1 --format=%h "$h"); git log -1 --format=%B "$h" | awk -v H="$s" -v L="$LABELS" -v T="$TEXTS" 'NF{ print "commit-message:" NR "@" H >> L; print $0 >> T }'
  done
else
  for v in GIT_AUTHOR_IDENT GIT_COMMITTER_IDENT; do
    id=$(git var $v 2>/dev/null) || continue
    nm=${id%% <*}; em=${id#*<}; em=${em%%>*}
    allow_identity "$nm" "$em" || emit CRITICAL IDENTITY-NOT-ALLOWED "git-config:0" "$v $nm <$em> (git config user.name/user.email)"
  done
fi

if [ "$HISTORY" = 1 ]; then
  git log --all -p -U0 --no-color --no-ext-diff --no-renames --format='@@C %h' 2>/dev/null \
    | awk -v L="$LABELS" -v T="$TEXTS" -v SELF='^(scripts/privacy-guard.sh|scripts/install-hooks.sh|.privacy-allowlist|.githooks/|.github/workflows/privacy-ci.yml)' -f "$TMP/hist.awk"
fi

LN_L=$(wc -l < "$LABELS" | tr -d ' '); LN_T=$(wc -l < "$TEXTS" | tr -d ' ')
[ "$LN_L" = "$LN_T" ] || { echo "privacy-guard: internal label/text misalignment ($LN_L vs $LN_T)" >&2; exit 2; }
while IFS="$(printf '\t')" read -r sev id flags re; do
  g=-anoE; case "$flags" in *i*) g=-anoiE;; esac
  t=x; case "$flags" in *a*) t=a;; esac
  grep $g -e "$re" "$TEXTS" | awk -F'\t' -v S="$sev" -v I="$id" -v M=o -v H= -v T="$t" -f "$TMP/join.awk" "$LABELS" - >> "$RAW"
done < "$RULES"
grep -anEi -e '(copyright|\(c\)|©)[ ]*(\(c\)|©)?[ ]*(19|20)[0-9][0-9]' "$TEXTS" | awk -F'\t' -v S=HIGH -v I=COPYRIGHT-HOLDER -v M=l -v H="$HOLDERS" -v T=x -f "$TMP/join.awk" "$LABELS" - >> "$RAW"

sort -u "$RAW" > "$TMP/uniq0"
awk -F'\t' '{ l=$3; if (l ~ /@/) { sub(/@.*/, "", l); h[$2 "\t" l "\t" $4] = h[$2 "\t" l "\t" $4] } else t[$2 "\t" l "\t" $4] = 1; row[NR] = $0; key[NR] = $2 "\t" l "\t" $4; hist[NR] = ($3 ~ /@/) }
  END { for (i = 1; i <= NR; i++) if (!(hist[i] && (key[i] in t))) print row[i] }' "$TMP/uniq0" > "$TMP/uniq"
: > "$TMP/final"
while IFS="$(printf '\t')" read -r sev id loc tok; do
  file=${loc%%:*}
  case "$id:$tok" in EMAIL:*@example.com|EMAIL:*@example.org|EMAIL:*@example.net) continue;; esac
  allow_token "$id" "$tok" && continue
  allow_path "$id" "$file" && continue
  printf '%s\t%s\t%s\t%s\t%s\n' "$(rank "$sev")" "$sev" "$id" "$loc" "$tok" >> "$TMP/final"
done < "$TMP/uniq"
sort -t"$(printf '\t')" -k1,1nr -k4,4 -k3,3 "$TMP/final" | cut -f2- > "$TMP/sorted"
[ -n "$TSV" ] && cp "$TMP/sorted" "$TSV"

cnt() { awk -F'\t' -v s="$1" '$1==s' "$TMP/sorted" | wc -l | tr -d ' '; }
C=$(cnt CRITICAL); H=$(cnt HIGH); M=$(cnt MEDIUM); I=$(cnt INFO)
if [ "$QUIET" = 0 ]; then
  awk -F'\t' '{ f=$3; sub(/:.*/, "", f); k=$1 "|" $2 "|" f; n[k]++; if (n[k] <= 3) printf "%-8s %-24s %s  %s\n", $1, $2, $3, $4; else if (n[k] == 4) { hold[k] = 1 } }
    END { for (k in n) if (n[k] > 3) { split(k, a, "|"); printf "%-8s %-24s %s  (+%d more hits in this file)\n", a[1], a[2], a[3], n[k] - 3 } }' "$TMP/sorted"
fi
echo "privacy-guard[$MODE$([ "$HISTORY" = 1 ] && echo +history)]: CRITICAL=$C HIGH=$H MEDIUM=$M INFO=$I"
fail=0
case "$FAIL_ON" in CRITICAL) [ "$C" -gt 0 ] && fail=1;; HIGH) [ $((C+H)) -gt 0 ] && fail=1;; *) [ $((C+H+M)) -gt 0 ] && fail=1;; esac
if [ "$fail" = 1 ]; then echo "privacy-guard: BLOCKED. Fix the leak, or (only if it is synthetic) add a reasoned line to .privacy-allowlist." >&2; exit 1; fi
exit 0
