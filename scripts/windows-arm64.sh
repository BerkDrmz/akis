#!/bin/bash
# macOS'ta Akış masaüstünü Windows ARM64 için çapraz derler (cargo-xwin).
#
# Gerekenler: `rustup target add aarch64-pc-windows-msvc`, `cargo install cargo-xwin`,
# LLVM (clang, clang-cl, lld-link, llvm-lib); LLVM_BIN ile yolu verilir.
# cargo-xwin Microsoft CRT/SDK başlıklarını indirir; bu Microsoft lisansının kabulüdür
# (XWIN_ACCEPT_LICENSE=1).
#
# Kullanım: LLVM_BIN=/yol/llvm/bin scripts/windows-arm64.sh [--debug]
# Çıktı: target/aarch64-pc-windows-msvc/{debug,release}/akis-desktop.exe
set -euo pipefail

: "${LLVM_BIN:?LLVM_BIN ile LLVM bin klasörünü verin}"
root="$(cd "$(dirname "$0")/.." && pwd)"

# ring gibi cc-rs paketleri cargo-xwin'in `/imsvc <yol>` bayraklarını `clang`a verir; clang
# sürücüsü bunu dosya sanır. Yalnızca Windows hedefinde `-isystem`e çevirip LLVM clang'ını
# çağıran sarmalayıcı; macOS hedefli derleme adımları Apple clang'ında kalır.
wrap="$root/target/xwin-sarmalayici"
mkdir -p "$wrap"
cat >"$wrap/clang" <<EOF
#!/bin/bash
case " \$* " in
  *"-pc-windows-msvc"*)
    args=()
    for a in "\$@"; do
      if [ "\$a" = "/imsvc" ]; then args+=("-isystem"); else args+=("\$a"); fi
    done
    exec "$LLVM_BIN/clang" "\${args[@]}" ;;
  *) exec /usr/bin/clang "\$@" ;;
esac
EOF
chmod +x "$wrap/clang"

export PATH="$wrap:$PATH:$LLVM_BIN"
export XWIN_ACCEPT_LICENSE=1 XWIN_ARCH=aarch64

cd "$root/apps/desktop"
exec npx tauri build --runner cargo-xwin --target aarch64-pc-windows-msvc --no-bundle "$@"
