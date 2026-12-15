#!/usr/bin/env bash
# Build the GitHub social preview (docs/social.png, 1280x640) from the dark
# screenshot. Run scripts/screenshots.sh first to refresh the screenshot.
#
# Needs: ImageMagick (magick) and the Inter font.
# Upload the result in the repository's Settings > General > Social preview;
# GitHub has no API for it.
set -euo pipefail

ROOT=$(cd "$(dirname "$0")/.." && pwd)
SHOT=$ROOT/docs/screenshots/main.webp
OUT=$ROOT/docs/social.png
W=1280
H=640

WORK=$(mktemp -d)
trap 'rm -rf "$WORK"' EXIT

# Background: the screenshot itself, blurred and darkened, so the colors match.
magick "$SHOT" -resize "${W}x${H}^" -gravity center -extent "${W}x${H}" \
    -blur 0x24 -fill '#05070b' -colorize 72% \
    \( -size "${H}x${W}" gradient:'#000000c0-#00000000' -rotate -90 \) -composite \
    "$WORK/bg.png"

# The window: scaled, with rounded corners, a thin border and a soft shadow.
SW=820
SH=$((SW * 900 / 1440))
R=14
magick "$SHOT" -resize "${SW}x${SH}!" \
    \( -size "${SW}x${SH}" xc:none -fill white -draw "roundrectangle 0,0,$((SW - 1)),$((SH - 1)),$R,$R" \) \
    -alpha set -compose DstIn -composite \
    \( -size "${SW}x${SH}" xc:none -fill none -stroke '#ffffff30' -strokewidth 2 \
        -draw "roundrectangle 1,1,$((SW - 2)),$((SH - 2)),$R,$R" \) \
    -compose Over -composite \
    "$WORK/window.png"
# -shadow pads its image by twice the blur radius on every side.
BLUR=24
magick "$WORK/window.png" -background black -shadow "70x${BLUR}+0+0" "$WORK/shadow.png"

# Text column on the left, the window on the right.
X=420
Y=$(((H - SH) / 2))
magick "$WORK/bg.png" \
    "$WORK/shadow.png" -geometry "+$((X - 2 * BLUR))+$((Y - 2 * BLUR + 16))" -compose Over -composite \
    "$WORK/window.png" -geometry "+$X+$Y" -compose Over -composite \
    -font Inter-Display-SemiBold -pointsize 64 -fill '#f4f6fa' \
    -annotate +56+$((Y + 64)) 'vessel-ui' \
    -font Inter-Display-Regular -pointsize 30 -fill '#c3c9d4' \
    -annotate +58+$((Y + 120)) 'A live view of every' \
    -annotate +58+$((Y + 160)) 'vessel agent'\''s screen.' \
    -font Inter-Regular -pointsize 22 -fill '#8b93a3' \
    -annotate +58+$((Y + SH - 44)) 'cargo install vessel-ui' \
    -annotate +58+$((Y + SH - 8)) 'github.com/bobisme/vessel-ui' \
    -strip "$OUT"
echo "$OUT"
