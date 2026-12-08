#!/bin/sh
# Measures an installed Zotify (PROGRESS.md's targets T1, T4, T5, T6, T10):
#   tools/measure.sh startup [BIN]     first frame on screen, 5 cold starts (quits each)
#   tools/measure.sh idle [BUS]        memory and CPU of the running app, paused, over 60 s
#   tools/measure.sh playing [BUS]     CPU while playing at volume 0 for 23 s, then pauses.
#                                      Once per song per app start: the scrobbler adds up
#                                      listening across pauses, and 30 s counts as a play
#                                      on the server (it can't be taken back).
#   tools/measure.sh quit [BIN] [N]    N start / play / quit cycles: every quit must end the
#                                      process within 1 s and restore the position
# BUS defaults to the installed app's MPRIS name. Only Zotify is ever addressed (never an
# untargeted media command). Start the app with ZOTIFY_TEST_VOLUME=0 for silent runs.
set -eu
cmd=${1:-}
bus=org.mpris.MediaPlayer2.zotify
path=/org/mpris/MediaPlayer2

pid_of() { busctl --user status "$1" 2>/dev/null | sed -n 's/^PID=//p'; }
ticks() { awk '{print $14 + $15}' "/proc/$1/stat"; }
mem() { awk '/^(RssAnon|RssFile|VmRSS):/ {printf "%s %s kB  ", $1, $2}' "/proc/$1/status"; awk '/^Pss:/ {print "Pss:", $2, "kB"}' "/proc/$1/smaps_rollup"; }
player() { busctl --user call "$bus" $path org.mpris.MediaPlayer2.Player "$1" >/dev/null; }
position() { busctl --user get-property "$bus" $path org.mpris.MediaPlayer2.Player Position | awk '{print int($2 / 1000)}'; }
status() { busctl --user get-property "$bus" $path org.mpris.MediaPlayer2.Player PlaybackStatus | awk '{print $2}' | tr -d '"'; }
# Wake-ups: voluntary + involuntary context switches of every thread.
switches() { cat /proc/"$1"/task/*/status 2>/dev/null | awk '/ctxt_switches/ {n += $2} END {print n}'; }
cpu() { # CPU % and wake-ups of pid $1 over $2 seconds
    hz=$(getconf CLK_TCK); a=$(ticks "$1"); w=$(switches "$1"); sleep "$2"; b=$(ticks "$1"); x=$(switches "$1")
    echo "$1 $a $b $2 $hz $((x - w))" | awk '{printf "%d ticks in %d s = %.3f %% CPU, %d thread wake-ups\n", $3 - $2, $4, ($3 - $2) / $5 / $4 * 100, $6}'
}

case "$cmd" in
startup)
    bin=${2:-$HOME/.local/share/zotify-desktop/zotify-desktop}
    for i in 1 2 3 4 5; do
        ZOTIFY_TEST_VOLUME=0 ZOTIFY_T0=$(date +%s%N) "$bin" --measure-startup 2>&1 | grep -i 'frame' || true
        sleep 1
    done
    ;;
idle)
    bus=${2:-$bus}; pid=$(pid_of "$bus"); [ -n "$pid" ] || { echo "Zotify isn't running"; exit 1; }
    echo "status: $(status)"; mem "$pid"; cpu "$pid" 60
    ;;
playing)
    bus=${2:-$bus}; pid=$(pid_of "$bus"); [ -n "$pid" ] || { echo "Zotify isn't running"; exit 1; }
    player Play; sleep 3; echo "status: $(status)"; cpu "$pid" 20; mem "$pid"; player Pause
    mpv=$(pgrep -P "$pid" mpv || true); [ -z "$mpv" ] || echo "(mpv runs in-process as libmpv: included above)"
    ;;
quit)
    bin=${2:-$HOME/.local/share/zotify-desktop/zotify-desktop}; n=${3:-30}; hangs=0; moved=0; saved=""
    for i in $(seq 1 "$n"); do
        ZOTIFY_TEST_VOLUME=0 "$bin" >/dev/null 2>&1 &
        tries=0; while [ -z "$(pid_of "$bus")" ] && [ $tries -lt 100 ]; do sleep 0.1; tries=$((tries + 1)); done
        pid=$(pid_of "$bus"); sleep 2
        restored=$(position)
        if [ -n "$saved" ] && [ $(( restored > saved ? restored - saved : saved - restored )) -gt 300 ]; then
            moved=$((moved + 1)); echo "cycle $i: saved at ${saved} ms, restored at ${restored} ms"
        fi
        player Play; sleep 2; player Pause; sleep 0.5; saved=$(position)
        t0=$(date +%s%N); busctl --user call "$bus" $path org.mpris.MediaPlayer2 Quit
        while kill -0 "$pid" 2>/dev/null && [ $(( ($(date +%s%N) - t0) / 1000000 )) -lt 3000 ]; do sleep 0.01; done
        ms=$(( ($(date +%s%N) - t0) / 1000000 ))
        if kill -0 "$pid" 2>/dev/null || [ "$ms" -gt 1000 ]; then hangs=$((hangs + 1)); echo "cycle $i: quit took ${ms} ms"; fi
    done
    echo "$n cycles: $hangs quits over 1 s, $moved positions not restored (within 0.3 s); last saved at ${saved} ms"
    ;;
*)
    sed -n '2,12p' "$0"; exit 1
    ;;
esac
