#!/bin/sh
# Rebuild README art. The screens are the real app on demo data
# (crates/crew/ui/src/readme.tsx), served by Vite on 127.0.0.1:1430.
set -e
cd "$(dirname "$0")"
CHROME="/Applications/Google Chrome.app/Contents/MacOS/Google Chrome"
UI="$PWD/../../crates/crew/ui"


"$CHROME" --headless=new --disable-gpu --hide-scrollbars \
  --force-device-scale-factor=2 --window-size=1600,480 \
  --screenshot="$PWD/hero.png" "file://$PWD/hero.html"
sips -z 480 1600 hero.png >/dev/null

if ! curl -fs http://127.0.0.1:1430/readme.html >/dev/null; then
  (cd "$UI" && npx vite --port 1430 --strictPort >/dev/null 2>&1) &
  VITE=$!
  trap 'kill $VITE 2>/dev/null' EXIT
  until curl -fs http://127.0.0.1:1430/readme.html >/dev/null; do sleep 0.3; done
fi

TMP=$(mktemp -d)
shot() { # name window-height
  "$CHROME" --headless=new --disable-gpu --hide-scrollbars \
    --force-device-scale-factor=2 --window-size=1120,$2 --virtual-time-budget=9000 \
    --screenshot="$TMP/$1.png" "http://127.0.0.1:1430/readme.html?shot=$1"
  "$CHROME" --headless=new --disable-gpu --hide-scrollbars \
    --force-device-scale-factor=2 --window-size=1280,$(($2 + 120)) \
    --screenshot="$PWD/$1.png" "file://$PWD/frame.html?img=$TMP/$1.png&h=$2"
}
# A phone: the same app at 390 px, which is the phone layout. Chrome keeps
# a headless window wider than that, so phone.mjs sets the width.
phone() { # name height
  node phone.mjs "$CHROME" "http://127.0.0.1:1430/readme.html?shot=$1" 390 $2 "$TMP/$1.png"
}
shot window 740
shot new-bot 740
shot routines 740
shot archive 740
# The phone section: the Mac making a connection code beside two phones, the
# bot list and a chat with a question card.
phone phone 780
phone phone-list 780
"$CHROME" --headless=new --disable-gpu --hide-scrollbars \
  --force-device-scale-factor=2 --window-size=1120,740 --virtual-time-budget=9000 \
  --screenshot="$TMP/mobile-mac.png" "http://127.0.0.1:1430/readme.html?shot=mobile"
"$CHROME" --headless=new --disable-gpu --hide-scrollbars \
  --force-device-scale-factor=2 --window-size=1280,720 \
  --screenshot="$PWD/mobile.png" \
  "file://$PWD/mobile.html?mac=$TMP/mobile-mac.png&list=$TMP/phone-list.png&chat=$TMP/phone.png"
rm -r "$TMP"
echo "wrote $PWD/hero.png window.png new-bot.png routines.png archive.png mobile.png"
