#!/bin/sh
set -eu
cd "$(dirname "$0")"
# A hook can export the parent repository's Git environment to these checkouts.
for var in $(git rev-parse --local-env-vars); do unset "$var"; done

checkout() {
  name=$1 url=$2 rev=$3
  if [ "$mode" = setup ] && [ ! -e ".deps/$name" ]; then
    git init ".deps/$name"
    git -C ".deps/$name" remote add origin "$url"
    git -C ".deps/$name" fetch --depth 1 origin "$rev"
    git -C ".deps/$name" checkout --detach FETCH_HEAD
  fi
  test -e ".deps/$name/.git" || {
    echo "Missing $name checkout at .deps/$name. Run ./bootstrap.sh first." >&2
    exit 1
  }
  actual=$(git -C ".deps/$name" rev-parse --verify HEAD) || actual="unreadable HEAD"
  test "$actual" = "$rev" || {
    echo "$name checkout has $actual, expected $rev. Run ./bootstrap.sh in a fresh worktree without sharing .deps." >&2
    exit 1
  }
}

mode=${1:-setup}
zed_rev=2a857f5f2ec368745c1af5209d49836968fe75b8
set --
for name in idle glyph-dilation retained-backbuffer present-render-pass fit-truncated-row retained-group-rects macos-sized-font lazy-tab-order; do
  set -- "$@" "$PWD/patches/gpui-$name.patch"
done

# Daily builds only repair Ghostty. GPUI checks never fetch or patch the checkout.
if [ "$mode" != --ghostty-only ]; then
  checkout zed https://github.com/zed-industries/zed.git "$zed_rev"
  python3 -I patches/gpui/prepare.py "$mode" "$zed_rev" "$@"
  if [ "$mode" = --check-gpui ]; then exit 0; fi
fi
checkout libghostty-rs https://github.com/Uzaaft/libghostty-rs.git 0ef80413de1326685743378efbfa06d849e041a7

# Backport libghostty-rs e7edf5f: Cargo resolves watched paths from the crate root.
libghostty_patch=$PWD/patches/libghostty-rerun-if-changed.patch
if ! git -C .deps/libghostty-rs apply --reverse --check "$libghostty_patch" 2>/dev/null; then
  git -C .deps/libghostty-rs apply "$libghostty_patch"
fi
if [ "$mode" = --ghostty-only ]; then
  test -f .deps/zbus-5.19.0/Cargo.toml || {
    echo "Missing patched zbus. Run python3 -I patches/zbus/prepare.py once." >&2; exit 1;
  }
  exit 0
fi

# Cargo resolves the Linux desktop dependencies on every platform.
python3 -I patches/zbus/prepare.py

"${ZIG:-zig}" version

# Ghostty pins this Zig package to a Codeberg archive that can fail on cold CI runners.
# Seed Zig's normal content-addressed cache. System-cache builds use their own packages.
if [ -z "${GHOSTTY_ZIG_SYSTEM_DIR:-}" ]; then
  translate_c_archive=$PWD/patches/translate-c/translate-c-4e879eb8.tar.gz
  translate_c_hash=translate_c-0.0.0-Q_BUWhVNBwDOEcIqub4VFPJPB6D9dgwzUMHTX5KWr8Xr
  mkdir -p .deps/zig-fetch
  # Zig 0.16 needs a project directory even when fetch is only seeding the cache.
  printf '%s\n' 'pub fn build(_: *@import("std").Build) void {}' > .deps/zig-fetch/build.zig
  translate_c_zig=$(command -v "${ZIG:-zig}")
  case "$translate_c_zig" in
    /*|[A-Za-z]:*) ;;
    *) translate_c_zig=$PWD/$translate_c_zig ;;
  esac
  fetched_hash=$(cd .deps/zig-fetch && "$translate_c_zig" fetch "$translate_c_archive")
  if [ "$fetched_hash" != "$translate_c_hash" ]; then
    printf 'Ghostty translate-c hash mismatch (expected %s, got %s)\n' "$translate_c_hash" "$fetched_hash" >&2
    exit 1
  fi
  printf 'Verified Ghostty translate-c package %s\n' "$fetched_hash"
fi
printf '%s\n' 'Dependencies ready. Build with Xcode available and Zig 0.16.x.'
# libghostty-vt-sys clones Ghostty into the build directory on its first build (unless
# GHOSTTY_SOURCE_DIR points at a checkout), so that build still needs the network.
printf '%s\n' 'The first build also downloads the Ghostty source; keep the network up, or retry if it times out.'
