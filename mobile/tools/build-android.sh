#!/usr/bin/env bash
# Builds an installable Android APK from a clean checkout: mobile/tools/build-android.sh
# Needs Bun, a JDK 17 (JAVA_HOME) and the Android SDK (ANDROID_HOME).
#
# The APK is signed with the React Native template's debug key. That key is public, so
# anyone can sign an "update" to this package: it is for testing, never for publishing.
# tools/sign-android.sh replaces the signature with a private key.
#
# FIBO_ANDROID_ABIS: comma-separated, default arm64-v8a; add x86_64 for an Intel emulator.
# FIBO_ANDROID_REUSE_TREE=1: skip the clean-tree check (local iteration only).
set -euo pipefail
cd "$(dirname "$0")/.."
root="$(cd .. && pwd)"
out="$root/target/android"
abis="${FIBO_ANDROID_ABIS:-arm64-v8a}"

: "${JAVA_HOME:?set it to a JDK 17}"
: "${ANDROID_HOME:?set it to the Android SDK}"
# mobile/android is ignored by git, so a stale one would go into the package unnoticed.
if [ -z "${FIBO_ANDROID_REUSE_TREE:-}" ] && [ -n "$(git status --porcelain -- . ../crates/fibo-remote/vectors)" ]; then
  echo "mobile/ has uncommitted changes; commit them, or set FIBO_ANDROID_REUSE_TREE=1" >&2
  exit 1
fi

rm -rf "$out"
mkdir -p "$out"
bun install --frozen-lockfile
CI=1 bunx expo prebuild --platform android --no-install --clean
if ! (cd android && ./gradlew assembleRelease --no-daemon --console=plain \
  "-PreactNativeArchitectures=$abis") > "$out/build.log" 2>&1; then
  tail -60 "$out/build.log" >&2
  exit 1
fi

version="$(bun -p 'require("./app.json").expo.version')"
apk="$out/Fibo-Android-$version-${abis//,/-}-test.apk"
cp android/app/build/outputs/apk/release/app-release.apk "$apk"
bash tools/inspect-android.sh "$apk" | tee "$out/build-manifest.txt"
printf 'Test-signed APK: %s\n' "$apk"
