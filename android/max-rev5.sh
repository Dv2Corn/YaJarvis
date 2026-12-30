#!/system/bin/sh
# Foreground preview for a YNDX-00053 with an already authorized Android shell.
# No boot hooks, network changes, background installation or system process management.
set -eu
umask 077
die() { echo "Max rev5: $*" >&2; exit 1; }
mode=${1:---check}
case "$mode" in
    --check|--panel|--voice) ;;
    *) die 'Usage: max-rev5.sh [--check | --panel | --voice]' ;;
esac
[ "$#" -le 1 ] || die 'Expected a single mode'
cd "$(dirname "$0")"
base=$(pwd -P)
[ "$(id -u)" = 2000 ] || die 'Run from an authorized Android shell (UID 2000), without root'
[ "$(getprop ro.product.model)" = yandexstation_2 ] || die 'Unexpected platform'
case "$(getprop ro.boot.hardware.revision)" in
    5|rev5) ;;
    *) die 'Expected hardware revision 5' ;;
esac
[ "$(getprop ro.build.version.sdk)" = 28 ] || die 'This preview targets Android 9 (API 28)'
[ "$(getprop ro.product.cpu.abi)" = arm64-v8a ] || die 'Expected arm64-v8a'
[ -w "$base" ] || die 'Bundle directory is not writable'
[ "${#base}" -le 80 ] || die 'Use a shorter path for the microphone socket'
for bin in jarvisd vqe-bridge mini1-pcm aaudio-sink; do
    [ -f "$bin" ] && [ -x "$bin" ] && [ ! -L "$bin" ] || die "Missing or not executable: $bin"
done
for flag in no-alice no-mic jarvisd.sh; do
    [ ! -e "$flag" ] || die "Unexpected $flag, use a separate preview directory"
done
export ANDROID_DATA=/data ANDROID_ROOT=/system
unset LD_LIBRARY_PATH JARVIS_READY_PATH JARVIS_DNS_PORT
export JARVIS_NO_AUTOUPDATE=1 JARVIS_NO_COUNTER=1
version=$(./jarvisd --version) || die 'Could not load the core'
./vqe-bridge --help >/dev/null || die 'Could not load the microphone bridge'
./aaudio-sink </dev/null || die 'Could not load the player'
echo "Max rev5, API 28, ARM64. YaJarvis $version. Files checked, audio not tested."
[ "$mode" != --check ] || exit 0

run="$base/.max-run"
mkdir "$run" || die 'Another session or leftover .max-run directory'
core=''
bridge=''
biod=''
cleanup() {
    trap - EXIT INT TERM HUP
    for pid in "$bridge" "$biod" "$core"; do
        [ -n "$pid" ] || continue
        kill "$pid" 2>/dev/null || true
        wait "$pid" 2>/dev/null || true
    done
    rm -f "$run/mic.sock" "$run/multi.sock" "$run/raw_mic.sock"
    rmdir "$run" || true
}
trap 'cleanup' EXIT
trap 'exit 130' INT TERM HUP
export TMPDIR="$base"
if [ ! -e "$base/settings.json" ]; then
    # On YNDX-00053, yio_audio:9850 outputs VQE ~20 dB quieter than Buildroot vqe_0,
    # and software barge-in lacks a sample-locked reference on Android AAudio.
    printf '%s\n' '{"vol_scale":2,"volume":35,"mic_gain_db":20,"mic_boost_db":15,"wake_sensitivity":8,"voice_barge_in":false,"alice_wake_channels":true,"wake_check":false,"whisper_reply":false}' >"$base/settings.json"
    chmod 600 "$base/settings.json"
fi
if [ -n "${JARVIS_MIC_SOCK:-}" ]; then
    mic_sock="$JARVIS_MIC_SOCK"
elif [ -r /proc/net/unix ]; then
    mic_sock="@yj-rev5/mic.sock"
else
    mic_sock="$run/mic.sock"
fi
case "$mic_sock" in
    */*) mic_dir="${mic_sock%/*}" ;;
    *) mic_dir="." ;;
esac
raw_sock="$mic_dir/raw_mic.sock"
multi_sock="$mic_dir/multi.sock"
listen=${JARVIS_LISTEN:-}
if [ -z "$listen" ] && [ -f "$base/listen" ]; then
    IFS= read -r listen <"$base/listen" || true
fi
case "$listen" in
    ''|*[[:space:]]*) listen=127.0.0.1:8081 ;;
esac
echo "Panel $listen. Ctrl+C stops this session."
./jarvisd -data "$base" -listen "$listen" -mic "$mic_sock" &
core=$!
if [ "$mode" = --voice ]; then
    echo 'Voice enabled for this session. The selected provider can receive speech after activation.'
    attempts=0
    until { [ "${mic_sock#@}" != "$mic_sock" ] && grep -q "$mic_sock" /proc/net/unix 2>/dev/null; } || [ -S "$mic_sock" ]; do
        kill -0 "$core" 2>/dev/null || die 'Core failed to start'
        attempts=$((attempts+1))
        [ "$attempts" -le 15 ] || die 'Microphone socket did not appear'
        sleep 1
    done
    ./vqe-bridge --sock "$mic_sock" --raw-sock "$raw_sock" --raw-gain 4 --multi-sock "$multi_sock" --fallback-port 0 --first-frame-timeout 15 &
    bridge=$!
    if [ -x ./jarvis-bio ] && [ ! -L ./jarvis-bio ] && [ -f ./speaker_bio.onnx ]; then
        ./jarvis-bio --daemon &
        biod=$!
    fi
fi
while kill -0 "$core" 2>/dev/null; do
    if [ -n "$bridge" ]; then
        kill -0 "$bridge" 2>/dev/null || die 'Microphone bridge stopped'
    fi
    sleep 1
done
cleanup
die 'Core stopped'
