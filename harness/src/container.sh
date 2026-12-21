printf '%s\n' "$$"
input() {
  while IFS= read -r size && [ "$size" != 0 ]; do
    dd bs=64k count="$size" iflag=fullblock,count_bytes status=none || {
      printf 'failed' >&3
      exit 1
    }
  done
}
run() {
  "$@" 3>&- 5>&- 6>&-
  code=$?
  cat >/dev/null
  printf '%s' "$code" >&3
}
exec 5>&1 6>&2
while IFS= read -r marker; do
  set --
  arg=
  while IFS= read -r line; do
    case "$line" in
      +*) arg="$arg${line#+}
";;
      =*) set -- "$@" "$arg${line#=}"; arg=;;
      *) break;;
    esac
  done
  code=$(
    {
      {
        input | run "$@" 2>&1 >&4 | cat >&6
      } 4>&1 | cat >&5
    } 3>&1
  )
  case "$code" in ''|*[!0-9]*) exit 1;; esac
  printf '\000%s%03d' "$marker" "$code"
  printf '\000%s%03d' "$marker" "$code" >&2
done
