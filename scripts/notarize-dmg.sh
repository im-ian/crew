#!/usr/bin/env bash
# Notarizes a disk image and staples the ticket to it.
# Needs APPLE_API_KEY_PATH, APPLE_API_KEY and APPLE_API_ISSUER.
set -euo pipefail
dmg=$1

log=$(mktemp)
trap 'rm -f "$log"' EXIT
xcrun notarytool submit "$dmg" \
  --key "$APPLE_API_KEY_PATH" --key-id "$APPLE_API_KEY" --issuer "$APPLE_API_ISSUER" \
  --wait --timeout 30m 2>&1 | tee "$log"
# notarytool can exit 0 for an image Apple turned down, so the status decides.
grep -qE '^[[:space:]]*status: Accepted[[:space:]]*$' "$log" || {
  echo "notarization of $dmg was not accepted" >&2
  exit 1
}

# The ticket of an accepted image can reach the stapler late (exit 65).
# Only that is tried again: 7.5 minutes of waiting in all.
tries=6
for ((try = 1; ; try++)); do
  code=0
  xcrun stapler staple "$dmg" || code=$?
  [[ $code == 0 ]] && exit 0
  [[ $code == 65 && $try -lt $tries ]] || exit "$code"
  echo "no ticket yet, stapling again ($((try + 1)) of $tries)" >&2
  sleep $((try * ${STAPLE_WAIT_SECS:-30}))
done
