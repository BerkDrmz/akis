#!/bin/sh
# Bütün simge dosyalarını icons/kaynak/*.svg dosyalarından üretir (yalnızca macOS'ta çalışır).
set -eu
cd "$(dirname "$0")/.."
OUT=apps/desktop/src-tauri/icons
SRC=$OUT/kaynak
EXT=extensions/akis-browser/icons
TMP=$(mktemp -d)
trap 'rm -rf "$TMP"' EXIT
xcrun swiftc -O -o "$TMP/ciz" scripts/icons.swift

# ciz <piksel> <çıktı> [kırp]: 48 pikselden küçükler yalın çizimden.
ciz() {
  svg=$SRC/simge.svg
  [ "$1" -ge 48 ] || svg=$SRC/simge-kucuk.svg
  "$TMP/ciz" "$svg" "$2" "$1" ${3:-}
}

ciz 32 $OUT/32x32.png
ciz 64 $OUT/64x64.png
ciz 128 $OUT/128x128.png
ciz 256 "$OUT/128x128@2x.png"
ciz 512 $OUT/icon.png
ciz 1024 $OUT/source.png
"$TMP/ciz" $SRC/tepsi.svg $OUT/tray.png 44
ciz 32 $EXT/icon-32.png kırp
ciz 128 $EXT/icon-128.png kırp

mkdir "$TMP/a.iconset"
for s in 16 32 128 256 512; do
  ciz $s "$TMP/a.iconset/icon_${s}x$s.png"
  ciz $((s * 2)) "$TMP/a.iconset/icon_${s}x$s@2x.png"
done
iconutil -c icns -o $OUT/icon.icns "$TMP/a.iconset"

for s in 16 24 32 48 64 256; do ciz $s "$TMP/$s.png" kırp; done
python3 -I - "$TMP" $OUT/icon.ico <<'PY'
import struct, sys
tmp, out = sys.argv[1:]
sizes = [16, 24, 32, 48, 64, 256]
data = [open(f"{tmp}/{s}.png", "rb").read() for s in sizes]
at, head = 6 + 16 * len(sizes), struct.pack("<HHH", 0, 1, len(sizes))
for s, d in zip(sizes, data):
    head += struct.pack("<BBBBHHII", s % 256, s % 256, 0, 0, 1, 32, len(d), at)
    at += len(d)
open(out, "wb").write(head + b"".join(data))
PY
echo "simgeler hazır"
