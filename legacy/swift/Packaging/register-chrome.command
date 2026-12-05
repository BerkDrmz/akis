#!/bin/bash
set -euo pipefail
umask 077

resources="$(cd "$(dirname "$0")" && pwd -P)"
app="$(cd "$resources/../.." && pwd -P)"
host="local.akis.browser_bridge"
origin="chrome-extension://bpgeaniclffbpfkdhccfphalclogkkfd/"
support="$HOME/Library/Application Support"
allowlist="allowed_origins"
extension_folder="AkisChrome"
browser="Chrome"
profile="$support/Google/Chrome"

if [[ "${1:-}" == "--browser" && "$#" -ge 2 ]]; then
    case "$2" in
        edge) browser="Microsoft Edge"; profile="$support/Microsoft Edge" ;;
        brave) browser="Brave"; profile="$support/BraveSoftware/Brave-Browser" ;;
        firefox)
            browser="Firefox"
            profile="$support/Mozilla"
            origin="akis-links@akis.local"
            allowlist="allowed_extensions"
            extension_folder="AkisFirefox"
            ;;
        *) printf 'Desteklenmeyen tarayıcı.\n' >&2; exit 2 ;;
    esac
    shift 2
fi
if [[ "$#" == 2 && "$1" == "--profile-dir" && "$2" == /* ]]; then
    profile="$2"
elif [[ "$#" != 0 ]]; then
    printf 'Kullanım: %s [--browser edge|brave|firefox] [--profile-dir /mutlak/dizin]\n' "$0" >&2
    exit 2
fi

binary="$app/Contents/Helpers/AkisBrowserBridge.app/Contents/MacOS/AkisBrowserBridge"
[[ -x "$binary" ]] || { printf 'Akış bağlantı köprüsü bulunamadı.\n' >&2; exit 1; }
/usr/bin/codesign --verify --strict --deep "$app"
directory="$profile/NativeMessagingHosts"
mkdir -p "$directory"
target="$directory/$host.json"
if [[ -L "$target" ]]; then
    printf 'Bağlantı dosyası bir sembolik bağlantı: %s\n' "$target" >&2
    exit 1
fi
if [[ -e "$target" ]]; then
    if [[ ! -f "$target" ||
        "$(/usr/bin/plutil -extract name raw -expect string "$target" 2>/dev/null)" != "$host" ||
        "$(/usr/bin/plutil -extract type raw -expect string "$target" 2>/dev/null)" != "stdio" ||
        "$(/usr/bin/plutil -extract "$allowlist" raw -expect array "$target" 2>/dev/null)" != 1 ||
        "$(/usr/bin/plutil -extract "$allowlist.0" raw -expect string "$target" 2>/dev/null)" != "$origin" ]]; then
        printf 'Mevcut bağlantı dosyası farklı bir kuruluma ait: %s\n' "$target" >&2
        exit 1
    fi
fi

temporary="$(mktemp "$directory/.akis.XXXXXX")"
trap 'if [[ -f "$temporary" ]]; then unlink "$temporary"; fi' EXIT
/usr/bin/plutil -create xml1 "$temporary"
/usr/bin/plutil -insert name -string "$host" "$temporary"
/usr/bin/plutil -insert description -string "Akış HTTPS bağlantısı köprüsü" "$temporary"
/usr/bin/plutil -insert path -string "$binary" "$temporary"
/usr/bin/plutil -insert type -string stdio "$temporary"
/usr/bin/plutil -insert "$allowlist" -json "[\"$origin\"]" "$temporary"
/usr/bin/plutil -convert json "$temporary"
mv -f "$temporary" "$target"
printf '%s bağlantısı hazır. Uzantı klasörü:\n%s/%s\n' "$browser" "$resources" "$extension_folder"
