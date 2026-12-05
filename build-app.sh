#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")"

architecture="$(uname -m)"
if [[ "${1:-}" == "--universal" ]]; then
    swift build -c release --arch arm64 --arch x86_64
    binary_dir="$(swift build -c release --arch arm64 --arch x86_64 --show-bin-path)"
else
    swift build -c release --arch "$architecture"
    binary_dir="$(swift build -c release --arch "$architecture" --show-bin-path)"
fi

mkdir -p dist
stage="$(mktemp -d "$PWD/dist/.package.XXXXXX")"
trap 'rm -rf "$stage"' EXIT
app="$stage/Akis.app"
helper="$app/Contents/Helpers/AkisBrowserBridge.app"
mkdir -p "$app/Contents/MacOS" "$helper/Contents/MacOS" \
    "$app/Contents/Resources/AkisChrome" "$app/Contents/Resources/AkisFirefox"
install -m 755 "$binary_dir/Akis" "$app/Contents/MacOS/Akis"
install -m 755 "$binary_dir/AkisBrowserBridge" "$helper/Contents/MacOS/AkisBrowserBridge"
install -m 644 Packaging/BrowserBridge-Info.plist "$helper/Contents/Info.plist"
install -m 755 Packaging/register-{chrome,edge,brave,firefox}.command "$app/Contents/Resources/"
install -m 644 BrowserExtension/manifest.json BrowserExtension/background.js BrowserExtension/popup.html \
    BrowserExtension/popup.css BrowserExtension/popup.js "$app/Contents/Resources/AkisChrome/"
install -m 644 BrowserExtension/Firefox/{manifest.json,background.js,popup.html,popup.js} \
    BrowserExtension/popup.css "$app/Contents/Resources/AkisFirefox/"
install -m 644 Packaging/Info.plist "$app/Contents/Info.plist"
identity="${AKIS_SIGNING_IDENTITY:--}"
options=(--timestamp=none)
if [[ "$identity" != "-" ]]; then options=(--timestamp); fi
codesign --force --identifier local.akis.browser_bridge --options runtime "${options[@]}" \
    --entitlements Packaging/AkisBrowserBridge.entitlements --sign "$identity" "$helper"
codesign --force --options runtime "${options[@]}" --entitlements Packaging/Akis.entitlements --sign "$identity" "$app"
codesign --verify --strict --deep "$app"
if [[ -e dist/Akis.app || -L dist/Akis.app ]]; then
    mv dist/Akis.app "$stage/previous.app"
fi
if ! mv "$app" dist/Akis.app; then
    if [[ -e "$stage/previous.app" ]]; then mv "$stage/previous.app" dist/Akis.app; fi
    exit 1
fi
printf '%s\n' "$PWD/dist/Akis.app"
