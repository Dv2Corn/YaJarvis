#!/bin/sh
# Cross-compile jarvisd for Android 9 ARM64 (API 28, Bionic) with native netd DNS.
set -eu

DIR="$(cd "$(dirname "$0")" && pwd)"
ROOT="$(cd "$DIR/.." && pwd)"

find_tool() {
    name=$1
    ndk="${ANDROID_NDK_HOME:-${ANDROID_NDK_ROOT:-}}"
    if [ -n "$ndk" ]; then
        for host in darwin-arm64 darwin-x86_64 linux-x86_64; do
            cand="$ndk/toolchains/llvm/prebuilt/$host/bin/$name"
            if [ -x "$cand" ]; then
                echo "$cand"
                return 0
            fi
        done
    fi
    if command -v "$name" >/dev/null 2>&1; then
        command -v "$name"
        return 0
    fi
    return 1
}

NDK_CLANG="${NDK_CLANG:-$(find_tool aarch64-linux-android28-clang || true)}"
NDK_AR="${NDK_AR:-$(find_tool llvm-ar || true)}"
if [ -z "$NDK_CLANG" ] || [ ! -x "$NDK_CLANG" ]; then
    echo "aarch64-linux-android28-clang not found. Set NDK_CLANG or ANDROID_NDK_HOME." >&2
    exit 1
fi
if [ -z "$NDK_AR" ] || [ ! -x "$NDK_AR" ]; then
    echo "llvm-ar not found. Set NDK_AR or ANDROID_NDK_HOME." >&2
    exit 1
fi

if [ -z "${JARVIS_UI:-}" ] && [ ! -f "$ROOT/build/ui/panel/index.html" ]; then
    (cd "$ROOT" && npm run build:panel)
fi

ndk="${ANDROID_NDK_HOME:-${ANDROID_NDK_ROOT:-}}"
if [ -n "$ndk" ] && [ -f "$ndk/build/cmake/android.toolchain.cmake" ]; then
    CMAKE_TC="$ndk/build/cmake/android.toolchain.cmake"
else
    tc_dir="${TMPDIR:-/tmp}/yj-android-cmake"
    mkdir -p "$tc_dir"
    cp "$ROOT/scripts/aarch64-musl.cmake" "$tc_dir/android.toolchain.cmake"
    CMAKE_TC="$tc_dir/android.toolchain.cmake"
fi

export CC_aarch64_linux_android="$NDK_CLANG"
export CXX_aarch64_linux_android="$NDK_CLANG"
export AR_aarch64_linux_android="$NDK_AR"
export CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER="$NDK_CLANG"
export CARGO_TARGET_AARCH64_LINUX_ANDROID_RUSTFLAGS="${CARGO_TARGET_AARCH64_LINUX_ANDROID_RUSTFLAGS:--C link-arg=-Wl,-z,max-page-size=4096}"
export CMAKE_TOOLCHAIN_FILE_aarch64_linux_android="$CMAKE_TC"
export CMAKE_GENERATOR_aarch64_linux_android="${CMAKE_GENERATOR_aarch64_linux_android:-Ninja}"
export JARVIS_CMAKE_CC="$NDK_CLANG"
export JARVIS_CMAKE_AR="$NDK_AR"
export JARVIS_CMAKE_CPU=aarch64
export ANDROID_PLATFORM=android-28
export ANDROID_ABI=arm64-v8a
if [ -z "${JARVIS_VERSION:-}" ]; then
    JARVIS_VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' "$ROOT/jarvis/Cargo.toml" | head -n 1)
    export JARVIS_VERSION
fi

(cd "$ROOT/jarvis" && cargo build --locked --release --target aarch64-linux-android -p jarvis)

TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/jarvis/target}"
cp "$TARGET_DIR/aarch64-linux-android/release/jarvis" "$DIR/jarvisd-android-arm64"
chmod 755 "$DIR/jarvisd-android-arm64"
echo "Built $DIR/jarvisd-android-arm64"
