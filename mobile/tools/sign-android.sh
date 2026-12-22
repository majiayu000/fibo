#!/usr/bin/env bash
# Replaces an APK's signature with the release key:
#   mobile/tools/sign-android.sh <in.apk> <out.apk>
#
# FIBO_ANDROID_KEYSTORE           path of the keystore; it never goes into the repository
# FIBO_ANDROID_KEYSTORE_PASSWORD  its password; the key's own password must be the same
# FIBO_ANDROID_KEY_ALIAS          which key in it
#
# Android updates an installed app only from the same key, so losing this one means every
# user has to uninstall, which also removes their pairings.
set -euo pipefail
in="${1:?usage: sign-android.sh <in.apk> <out.apk>}"
out="${2:?usage: sign-android.sh <in.apk> <out.apk>}"
: "${ANDROID_HOME:?set it to the Android SDK}"
: "${FIBO_ANDROID_KEYSTORE:?no release keystore; see docs/phone-app/release-prep.md}"
: "${FIBO_ANDROID_KEYSTORE_PASSWORD:?missing}"
: "${FIBO_ANDROID_KEY_ALIAS:?missing}"
export FIBO_ANDROID_KEYSTORE_PASSWORD
tools="$(find "$ANDROID_HOME/build-tools" -mindepth 1 -maxdepth 1 | sort -V | tail -1)"

# The password goes through the environment: arguments show up in the process list.
"$tools/apksigner" sign --ks "$FIBO_ANDROID_KEYSTORE" --ks-key-alias "$FIBO_ANDROID_KEY_ALIAS" \
  --ks-pass env:FIBO_ANDROID_KEYSTORE_PASSWORD --out "$out" "$in"
rm -f "$out.idsig"
report="$(bash "$(dirname "$0")/inspect-android.sh" "$out")"
printf '%s\n' "$report"
if grep -q 'signing: public debug key' <<<"$report"; then
  rm -f "$out"
  echo "That keystore holds the public debug key; refusing to call this a release" >&2
  exit 1
fi
