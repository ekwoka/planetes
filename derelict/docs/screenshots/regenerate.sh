#!/usr/bin/env bash
# Regenerates every screenshot linked from derelict/PLAN.md, in sequence.
#
#     derelict/docs/screenshots/regenerate.sh
#
# Runs from anywhere (it changes to the workspace root). Each capture opens a window,
# takes its shots and exits. Every run gets a fresh scratch profile in a temp dir, so
# none of them reads or writes your real save. The `DERELICT_DEBUG_INVENTORY` demos
# keep their profile in memory anyway.
set -euo pipefail

cd "$(dirname "$0")/../../.."
S=derelict/docs/screenshots

SCRATCH=$(mktemp -d)
trap 'rm -rf "$SCRATCH"' EXIT
export PLANETES_PROFILE="$SCRATCH/profile.ron"

cargo build -p derelict

capture() {
    echo "==> $*"
    rm -f "$PLANETES_PROFILE"
    env "$@" cargo run -q -p derelict
}

# Station overview, loot room, depth (plan.capture.ron).
capture DERELICT_AUTODEPLOY=1 PLANETES_SEED=22 PLANETES_NO_CEILINGS=1 PLANETES_SHOW_ALL_LABELS=1 \
    PLANETES_CAPTURE_SCRIPT=$S/plan.capture.ron
# The ship on the pad: spawn view with the HUD, the pad, the ship, the hold.
capture DERELICT_AUTODEPLOY=1 PLANETES_SEED=22 \
    PLANETES_CAPTURE_SCRIPT=$S/ship.capture.ron
# D4: atmosphere lamps, hazards, sealed door.
capture DERELICT_AUTODEPLOY=1 PLANETES_SEED=22 PLANETES_NO_CEILINGS=1 \
    PLANETES_CAPTURE_SCRIPT=$S/d4.capture.ron
# D4: the O2 HUD in a vented room.
capture DERELICT_AUTODEPLOY=1 PLANETES_SEED=22 \
    DERELICT_DEBUG_TELEPORT=99,2.2,-27,60 DERELICT_DEBUG_OXYGEN=0.22 DERELICT_DEBUG_SUIT=0.7 \
    PLANETES_CAPTURE_SCRIPT=$S/hud-o2.capture.ron
# D5: a scanner pulse.
capture DERELICT_AUTODEPLOY=1 PLANETES_SEED=22 \
    DERELICT_DEBUG_TELEPORT=74,2.2,-16.2,62 DERELICT_DEBUG_SCAN=4.5 \
    PLANETES_CAPTURE_SCRIPT=$S/scanner.capture.ron
# D2: the inventory screen and the hub's next-run loadout.
capture DERELICT_DEBUG_INVENTORY=1 PLANETES_SEED=22 PLANETES_CAPTURE=$S/inventory.png
capture DERELICT_DEBUG_INVENTORY=hub PLANETES_CAPTURE=$S/hub-loadout.png
# D3: the hub of a new profile.
capture PLANETES_CAPTURE=$S/hub.png
# D6: the market column's tabs.
capture DERELICT_DEBUG_INVENTORY=sell PLANETES_CAPTURE=$S/quick-sell.png
capture DERELICT_DEBUG_INVENTORY=vendor PLANETES_CAPTURE=$S/vendor.png
capture DERELICT_DEBUG_INVENTORY=market PLANETES_CAPTURE=$S/market.png

echo "All screenshots regenerated in $S."
