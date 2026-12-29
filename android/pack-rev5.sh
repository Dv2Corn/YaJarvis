#!/bin/sh
# Usage: sh android/pack-rev5.sh path/to/jarvisd-android-arm64 new-output-directory
set -eu
[ "$#" -eq 2 ] || { echo "Expected core path and new output directory" >&2; exit 2; }
src=$(cd "$(dirname "$0")" && pwd)
core=$1
out=$2
hash_file() {
    if command -v sha256sum >/dev/null 2>&1; then
        sha256sum "$@"
    else
        shasum -a 256 "$@"
    fi
}

python3 -I - "$core" <<'PY'
import pathlib, struct, sys

p = pathlib.Path(sys.argv[1])
data = p.read_bytes()
if len(data) < 64 or data[:6] != b"\x7fELF\x02\x01":
    raise SystemExit("Expected 64-bit little-endian ELF core")
etype, emachine = struct.unpack_from("<HH", data, 16)
phoff, shoff = struct.unpack_from("<QQ", data, 32)
phentsize, phnum, shentsize, shnum, _ = struct.unpack_from("<HHHHH", data, 54)
if emachine != 183 or etype != 3:
    raise SystemExit(f"Expected ARM64 PIE (ET_DYN), got type={etype} machine={emachine}")
interp = None
for i in range(phnum):
    ptype, pflags, poff, _, _, pfilesz, _, _ = struct.unpack_from("<IIQQQQQQ", data, phoff + i * phentsize)
    if ptype == 1 and (pflags & 3) == 3:
        raise SystemExit("Rejected W+X segment in core")
    if ptype == 3:
        interp = data[poff:poff + pfilesz].rstrip(b"\x00")
if interp != b"/system/bin/linker64":
    raise SystemExit(f"Expected Android Bionic /system/bin/linker64, got {interp!r}")
sections = [struct.unpack_from("<IIQQQQIIQQ", data, shoff + i * shentsize) for i in range(shnum)]
libs = []
for s in sections:
    if s[1] == 6:
        strtab = data[sections[s[6]][4]:sections[s[6]][4] + sections[s[6]][5]]
        for dtag, dval in struct.iter_unpack("<QQ", data[s[4]:s[4] + s[5]]):
            if dtag == 1:
                libs.append(strtab[dval:].split(b"\x00", 1)[0].decode())
allowed = {"libc.so", "libdl.so", "libm.so"}
extra = set(libs) - allowed
if extra:
    raise SystemExit(f"Unexpected dynamic libraries for Android API 28: {sorted(extra)}")
PY

for file in aaudio-sink-arm64 vqe-bridge-arm64 mini1-pcm max-rev5.sh; do
    test -s "$src/$file" || { echo "Missing $file. Build android/ first." >&2; exit 1; }
done
for model in wake.bin oww.bin wake_oww.bin; do
    test -s "$src/../models/$model" || { echo "Missing models/$model" >&2; exit 1; }
done
mkdir "$out"
mkdir -m 700 "$out/preview"
cp "$core" "$out/preview/jarvisd"
cp "$src/aaudio-sink-arm64" "$out/preview/aaudio-sink"
cp "$src/vqe-bridge-arm64" "$out/preview/vqe-bridge"
cp "$src/mini1-pcm" "$src/max-rev5.sh" "$out/preview/"
cp "$src/../models/wake.bin" "$src/../models/oww.bin" "$src/../models/wake_oww.bin" "$out/preview/"
cp "$src/MAX-REV5.md" "$out/README.md"
cp "$src/../LICENSE" "$src/../CREDITS.md" "$src/../THIRD_PARTY.md" "$out/"
cp -R "$src/../LICENSES" "$out/"
(
    cd "$out"
    chmod 600 preview/*.bin
    chmod 700 preview/jarvisd preview/aaudio-sink preview/vqe-bridge preview/mini1-pcm preview/max-rev5.sh
    hash_file preview/* > SHA256SUMS
)
