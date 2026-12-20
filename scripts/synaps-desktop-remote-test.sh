#!/bin/bash
# The launcher's own tests (scripts/synaps-desktop-remote; app control's
# §6 family 4, "two launcher lifetimes on one host"), with a fake ssh and a
# fake desk: no build, no host. Two launches at once each get a folder of
# their own (0700, under $XDG_RUNTIME_DIR) holding their four forwards, and
# each desk is told its own; one ending (its desk's exit, its status kept;
# or its launcher sent SIGTERM) removes its folder and stops its tunnel, and
# leaves the other's folder, sockets, tunnel, desk and launcher as they
# were. Two pairs: in the first a's desk exits while b runs, then b's
# launcher gets SIGTERM alone; in the second d's launcher gets SIGTERM
# while c runs. Run by CI's `ci` job.
set -u
here=$(cd "$(dirname "$0")" && pwd)
t=$(mktemp -d)
bad=0
pids=()
cleanup() {
  for f in "$t"/log/desk.*; do [ -e "$f" ] && echo 0 > "$t/log/stop.${f##*.}"; done
  for p in "${pids[@]}"; do kill "$p" 2> /dev/null; done
  wait 2> /dev/null
  rm -rf "$t"
}
trap cleanup EXIT
mkdir -p "$t/bin" "$t/log" "$t/run"
chmod 0700 "$t/run"
export FAKE_LOG="$t/log"

# ssh: `echo $HOME` on the host; or the tunnel, each -L's local end bound
# as a socket and held until it is killed. Its pid and its local ends go
# to the log.
cat > "$t/bin/ssh" <<'SSH'
#!/bin/bash
if [ "${*: -1}" = 'echo $HOME' ]; then echo /home/fake; exit 0; fi
locals=()
while [ $# -gt 0 ]; do
  case "$1" in
    -L) locals+=("${2%%:*}"); shift 2 ;;
    *) shift ;;
  esac
done
printf '%s\n' "${locals[@]}" > "$FAKE_LOG/ssh.$$"
exec python3 -c '
import signal, socket, sys, time
held = []
for p in sys.argv[1:]:
    s = socket.socket(socket.AF_UNIX)
    s.bind(p)
    s.listen(1)
    held.append(s)
signal.signal(signal.SIGTERM, lambda *_: sys.exit(0))
while True:
    time.sleep(3600)
' "${locals[@]}"
SSH
# The desk: says what it was told (its pid, its sockets), then runs until
# told to stop, exiting with the status it is given.
cat > "$t/bin/desk" <<'DESK'
#!/bin/bash
name="${*: -1}"
{
  echo "pid $$"
  echo "daemon $2"
  echo "control $SYNAPS_DESK_CONTROL_SOCKET"
  echo "pages $SYNAPS_PAGES_SOCKET"
  echo "telemetry $SYNAPS_TELEMETRY_SOCKET"
} > "$FAKE_LOG/desk.$name.part"
mv "$FAKE_LOG/desk.$name.part" "$FAKE_LOG/desk.$name"
while [ ! -e "$FAKE_LOG/stop.$name" ]; do sleep 0.05; done
exit "$(cat "$FAKE_LOG/stop.$name")"
DESK
chmod +x "$t/bin/ssh" "$t/bin/desk"

fail() { echo "FAIL $*"; bad=1; }
# `$@` holds within 10 s.
within() {
  local by=$((SECONDS + 10))
  until "$@"; do
    [ "$SECONDS" -lt "$by" ] || return 1
    sleep 0.05
  done
}
gone() { ! kill -0 "$1" 2> /dev/null; }
said() { [ -e "$t/log/desk.$1" ]; }
# What desk $1 was told: field $2.
told() { awk -v k="$2" '$1 == k { print $2 }' "$t/log/desk.$1"; }
# Launch $1's folder: where its desk was told its forwards are.
folder() { dirname "$(told "$1" control)"; }
# Launch $1's tunnel: the fake ssh that bound its folder's sockets.
tunnel() {
  local f
  for f in "$t"/log/ssh.*; do
    [ "$(dirname "$(head -n 1 "$f")")" = "$(folder "$1")" ] && { echo "${f##*.}"; return; }
  done
}
# Launch $1's folder as it should be while it runs: its own, 0700, under
# the runtime dir, its four sockets in it and nothing told outside it.
whole() {
  local d k p
  d=$(folder "$1")
  [ "$(dirname "$d")" = "$t/run" ] && [[ "$(basename "$d")" == synaps-desktop-remote.* ]] || { fail "$1: folder $d is not under the runtime dir"; return; }
  [ "$(stat -c %a "$d")" = 700 ] || fail "$1: folder $d is $(stat -c %a "$d"), not 700"
  for k in daemon control pages telemetry; do
    p=$(told "$1" "$k")
    [ "$(dirname "$p")" = "$d" ] || fail "$1: $k at $p, outside its folder $d"
    [ -S "$p" ] || fail "$1: $k's socket $p is not there"
  done
  [ -n "$(tunnel "$1")" ] && kill -0 "$(tunnel "$1")" 2> /dev/null || fail "$1: no tunnel running"
}
# Launch $1's folder and what is in it, each entry's inode, mode and type:
# the same later only if nothing was removed, made again or changed.
snap() { stat -c '%n %i %a %F' "$(folder "$1")" "$(folder "$1")"/* | sort; }

# Launch $1, in the background (`$!` its launcher).
launch() {
  PATH="$t/bin:$PATH" XDG_RUNTIME_DIR="$t/run" SYNAPS_DESKTOP_BIN="$t/bin/desk" \
    bash "$here/synaps-desktop-remote" fakehost "$1" > "$t/log/out.$1" 2>&1 &
  pids+=($!)
}

# Two at once.
launch a
a=$!
launch b
b=$!
within said a && within said b || { fail "the two desks never started"; cat "$t"/log/out.*; exit 1; }
within test -n "$(tunnel a)" && within test -n "$(tunnel b)" || fail "a tunnel never came up"
[ "$(folder a)" != "$(folder b)" ] || fail "both launches in one folder: $(folder a)"
whole a
whole b
ta=$(tunnel a) tb=$(tunnel b) db=$(told b pid) fb=$(folder b)

# a's desk exits 3: its launcher exits 3, its folder and tunnel gone; b's
# folder, sockets, tunnel and desk as they were.
echo 3 > "$t/log/stop.a"
wait "$a"
rc=$?
[ "$rc" = 3 ] || fail "a's launcher exited $rc, not its desk's 3"
[ ! -e "$(folder a)" ] || fail "a's folder $(folder a) left behind"
within gone "$ta" || fail "a's tunnel $ta still running"
whole b
kill -0 "$db" 2> /dev/null || fail "b's desk ended with a"

# b's launcher sent SIGTERM, a already gone: its folder and tunnel go, by
# the same cleanup.
kill -TERM "$b"
wait "$b"
rc=$?
[ "$rc" != 0 ] || fail "b's launcher, sent SIGTERM, exited 0"
[ ! -e "$fb" ] || fail "b's folder $fb left behind"
within gone "$tb" || fail "b's tunnel $tb still running"
echo 0 > "$t/log/stop.b"

# The second pair: d's launcher sent SIGTERM while c runs. d's folder and
# tunnel go; c's folder (each entry as it was), sockets, tunnel, desk and
# launcher are untouched. Then c's desk exits 0, and c cleans up after
# itself.
launch c
c=$!
launch d
d=$!
within said c && within said d || { fail "the second pair's desks never started"; cat "$t"/log/out.*; exit 1; }
within test -n "$(tunnel c)" && within test -n "$(tunnel d)" || fail "a tunnel of the second pair never came up"
[ "$(folder c)" != "$(folder d)" ] || fail "both launches in one folder: $(folder c)"
whole c
whole d
tc=$(tunnel c) td=$(tunnel d) dc=$(told c pid) fc=$(folder c) fd=$(folder d) was=$(snap c)
kill -TERM "$d"
wait "$d"
rc=$?
[ "$rc" != 0 ] || fail "d's launcher, sent SIGTERM, exited 0"
[ ! -e "$fd" ] || fail "d's folder $fd left behind"
within gone "$td" || fail "d's tunnel $td still running"
echo 0 > "$t/log/stop.d"
whole c
[ "$(snap c)" = "$was" ] || fail "c's folder changed with d's SIGTERM: $(snap c), was $was"
kill -0 "$tc" 2> /dev/null || fail "c's tunnel ended with d's SIGTERM"
kill -0 "$dc" 2> /dev/null || fail "c's desk ended with d's SIGTERM"
kill -0 "$c" 2> /dev/null || fail "c's launcher ended with d's SIGTERM"
echo 0 > "$t/log/stop.c"
wait "$c"
rc=$?
[ "$rc" = 0 ] || fail "c's launcher exited $rc, not its desk's 0"
[ ! -e "$fc" ] || fail "c's folder $fc left behind"
within gone "$tc" || fail "c's tunnel $tc still running"

# Nothing of any launch left in the runtime dir.
left=$(find "$t/run" -mindepth 1)
[ -z "$left" ] || fail "left in the runtime dir: $left"

[ "$bad" = 0 ] && echo "launcher: two lifetimes, each cleaned up on its own, SIGTERM with a sibling alive included: ok"
exit "$bad"
