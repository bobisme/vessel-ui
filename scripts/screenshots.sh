#!/usr/bin/env bash
# Regenerate the README screenshots in docs/screenshots/.
#
# Starts a throwaway vessel server with a few demo agents and renders
# vessel-ui with --shot. --shot draws the frame offscreen through the same GPU
# path as the window, so this needs no compositor or window placement, and
# every run gives the same size. A stand-in agentbus reports fixed agent
# states so the state badges show. Your vessel server, your agents and
# ~/.config/vessel are not used.
#
# Needs: vessel, python3, ImageMagick (magick).
# Usage: scripts/screenshots.sh
set -euo pipefail

ROOT=$(cd "$(dirname "$0")/.." && pwd)
OUT=$ROOT/docs/screenshots
WIDTH=1440 # logical pixels, like a window of this size
HEIGHT=900
SCALE=2 # render at 2x so text stays sharp on HiDPI screens

for tool in vessel python3 magick; do
    command -v "$tool" >/dev/null || { echo "screenshots: $tool not found" >&2; exit 1; }
done

WORK=$(mktemp -d)
export VESSEL_SOCKET=$WORK/vessel.sock
SERVER_PID=
cleanup() {
    if [[ -n $SERVER_PID ]]; then
        vessel shutdown >/dev/null 2>&1 || kill "$SERVER_PID" 2>/dev/null || true
        wait "$SERVER_PID" 2>/dev/null || true
    fi
    rm -rf "$WORK"
    return 0
}
trap cleanup EXIT

echo "building…"
cargo build --release --quiet --manifest-path "$ROOT/Cargo.toml"
BIN=$ROOT/target/release/vessel-ui

# ------------------------------------------------------------- stand-in agentbus
# `agentbus sessions --pid N --json`, answered from the agent's DEMO_STATE.
mkdir -p "$WORK/bin"
cat >"$WORK/bin/agentbus" <<'EOF'
#!/bin/sh
state=$(tr '\0' '\n' <"/proc/$3/environ" 2>/dev/null | sed -n 's/^DEMO_STATE=//p')
now=$(date +%s)
case $state in
working) cat <<JSON
[{"state":"working","model":"gpt-6-sol","effort":"xhigh","title":"Security review of the auth changes",
  "tokens":{"context":186412,"output":9120},"tools":23,"last_tool":"exec",
  "state_since":$((now - 252)),"subagents":[{"state":"working"},{"state":"working"}]}]
JSON
;;
blocked) cat <<JSON
[{"state":"blocked","detail":"permission","model":"claude-opus-5-5","effort":"high",
  "title":"Fix the flaky scan_timing test","tokens":{"context":88123,"output":4000},
  "tools":41,"last_tool":"Bash","state_since":$((now - 75)),"subagents":[]}]
JSON
;;
idle) cat <<JSON
[{"state":"idle","model":"claude-sonnet-5-5","title":"Kettle handoff notes",
  "tokens":{"context":51000,"output":900},"tools":7,"state_since":$((now - 3960)),"subagents":[]}]
JSON
;;
*) echo "[]" ;;
esac
EOF
chmod +x "$WORK/bin/agentbus"

# ------------------------------------------------------------------ demo agents
vessel server >"$WORK/server.log" 2>&1 &
SERVER_PID=$!
for _ in $(seq 50); do [[ -S $VESSEL_SOCKET ]] && break; sleep 0.1; done
[[ -S $VESSEL_SOCKET ]] || { cat "$WORK/server.log" >&2; exit 1; }

SCREENS=$ROOT/scripts/demo_screens.py
demo() { # demo NAME STATE ROWS COLS LABELS... -- COMMAND...
    local name=$1 state=$2 rows=$3 cols=$4
    shift 4
    local labels=()
    while [[ $1 != -- ]]; do labels+=(-l "$1"); shift; done
    shift
    vessel spawn -n "$name" --rows "$rows" --cols "$cols" --cwd "$ROOT" \
        --env DEMO_STATE="$state" "${labels[@]}" -- "$@" >/dev/null
}
demo security-review working 30 100 \
    project:teapot role:security-review workspace:bn-1n7m review:cr-y2a9wf \
    -- sh -c "python3 '$SCREENS' security-review; exec sleep infinity"
demo flaky-fix blocked 24 80 project:teapot role:implementer workspace:bn-22qk \
    -- sh -c "python3 '$SCREENS' flaky-fix; exec sleep infinity"
demo notes idle 24 80 project:kettle role:writer \
    -- sh -c "python3 '$SCREENS' notes; exec sleep infinity"
# A real program, not an agent: vessel-ui's own tests.
demo tests none 24 90 project:vessel-ui ci \
    -- scripts/keep-open cargo test --release --color always

vessel wait tests --contains "test result" -t 300 >/dev/null
for name in security-review flaky-fix notes tests; do
    vessel wait "$name" --stable 500 -t 30 >/dev/null
done

# ------------------------------------------------------------------------ shots
# shot NAME [vessel-ui args...]
shot() {
    local name=$1
    shift
    mkdir -p "$WORK/config-$name" "$OUT"
    XDG_CONFIG_HOME=$WORK/config-$name PATH=$WORK/bin:$PATH "$BIN" \
        --shot "$WORK/$name.png" --shot-size "$((WIDTH * SCALE))x$((HEIGHT * SCALE))" \
        --shot-scale "$SCALE" "$@" >/dev/null
    magick "$WORK/$name.png" -quality 90 -define webp:method=6 "$OUT/$name.webp"
    echo "  $OUT/$name.webp ($(du -h "$OUT/$name.webp" | cut -f1))"
}
# shot_config NAME TOML [vessel-ui args...]: a shot with its own ui.toml.
shot_config() {
    local name=$1 toml=$2
    shift 2
    mkdir -p "$WORK/config-$name/vessel"
    printf '%s\n' "$toml" >"$WORK/config-$name/vessel/ui.toml"
    shot "$name" "$@"
}

echo "capturing…"
shot main
shot spotlight --shot-hover project:teapot
shot_config light '[colors]
theme = "light"' --filter project:teapot
