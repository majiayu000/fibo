#!/usr/bin/env bash
# Says what an APK is, and refuses one that would not install or would open without its
# code: mobile/tools/inspect-android.sh <file.apk>
set -euo pipefail
apk="${1:?usage: inspect-android.sh <file.apk>}"
: "${ANDROID_HOME:?set it to the Android SDK}"
tools="$(find "$ANDROID_HOME/build-tools" -mindepth 1 -maxdepth 1 | sort -V | tail -1)"

# The debug.keystore every React Native project ships; whoever has it can sign our name.
public_key=fac61745dc0903786fb9ede62a962b399f7348f0bb6f899b8332667591033b9c

"$tools/zipalign" -c 4 "$apk"
unzip -tq "$apk" assets/index.android.bundle >/dev/null
certs="$("$tools/apksigner" verify --print-certs "$apk")"
digest="$(sed -n 's/^.*certificate SHA-256 digest: //p' <<<"$certs" | head -1)"
[ -n "$digest" ]
badging="$("$tools/aapt2" dump badging "$apk")"
sed -n -E '/^(package|minSdkVersion|targetSdkVersion|native-code)/p' <<<"$badging"
printf 'certificate SHA-256: %s\n' "$digest"
if [ "$digest" = "$public_key" ]; then
  printf 'signing: public debug key, for testing only\n'
else
  printf 'signing: private key\n'
fi
if command -v sha256sum >/dev/null; then sha256sum "$apk"; else shasum -a 256 "$apk"; fi
printf 'commit: %s\n' "$(git -C "$(dirname "$0")" rev-parse HEAD)"
