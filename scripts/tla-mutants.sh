tla_hit() {
  _log=$1; _kind=$2; _name=$3
  if [ "$_kind" = "INVARIANT" ]; then
    grep -q "Invariant ${_name} is violated" "$_log"
  else
    grep -q "property ${_name} is violated" "$_log"
  fi
}

tla_isolated_cfg() {
  _base=$1; _kind=$2; _name=$3; _out=$4
  awk '!/^INVARIANT / && !/^PROPERTY /' "$_base" > "$_out"
  printf '%s %s\n' "$_kind" "$_name" >> "$_out"
}

tla_apply_spec() {
  _work=$1; _src=$2; _patch=$3; _name=$4
  rm -rf "$_work"
  mkdir -p "$_work"
  cp "$_src" "$_work/$_name"
  if [ -n "$_patch" ]; then
    ( cd "$_work" && patch -p1 --forward --batch --silent < "$_patch" )
  fi
}

tla_expect_name() {
  _line=$1
  printf '%s\n' "${_line#* }"
}
