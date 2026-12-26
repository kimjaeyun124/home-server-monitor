#!/bin/sh
set -eu

[ "$(uname -s)" = Darwin ] || { echo 'macOS에서 빌드하세요.' >&2; exit 1; }
cd "$(dirname "$0")"
base=$(pwd -P)
release="$base/target/release"
# 별도 worktree에서도 실행용 앱은 기본 작업 폴더 한 곳에만 둔다.
if [ "$(git rev-parse --show-toplevel 2>/dev/null)" = "$(cd ../.. && pwd -P)" ]; then
    primary=$(git worktree list --porcelain | sed -n '1s/^worktree //p')
    [ -n "$primary" ] && [ -d "$primary/apps/desktop-gpui" ] || {
        echo '기본 작업 폴더를 확인할 수 없습니다.' >&2
        exit 1
    }
    release="$primary/apps/desktop-gpui/target/release"
fi
destination="$release/Home Server Preview.app"

# 재빌드해도 앱 서명 요건을 유지한다. 키체인은 실행 파일 해시도 별도로 확인할 수 있다.
signing_file="$HOME/Library/Application Support/com.homeservermonitor.gpui-preview/signing-identity"
keychain="$HOME/Library/Keychains/login.keychain-db"
identity=-
if [ -e "$signing_file" ] || [ -L "$signing_file" ]; then
    [ -f "$signing_file" ] && [ ! -L "$signing_file" ] || {
        echo '미리보기 서명 설정 파일을 확인하세요.' >&2
        exit 1
    }
    identity=$(cat "$signing_file")
    if [ "${#identity}" -ne 40 ] || ! printf '%s\n' "$identity" | grep -Eq '^[0-9A-Fa-f]{40}$'; then
        echo '미리보기 인증서 지문을 확인하세요.' >&2
        exit 1
    fi
    if ! /usr/bin/security find-identity -p codesigning "$keychain" |
        grep -Fiq "$identity \"Home Server Preview Local Signing\""; then
        echo '로그인 키체인에서 등록한 Home Server 전용 인증서와 개인 키를 찾을 수 없습니다.' >&2
        exit 1
    fi
elif [ "${HSM_G10_PROFILE_SHA256+set}" = set ] ||
    { [ -e "$destination" ] && ! /usr/bin/codesign -dv "$destination" 2>&1 | grep -qx 'Signature=adhoc'; }; then
    echo '전용 서명 설정이 없습니다. README의 Mac 미리보기 서명 절차를 확인하세요.' >&2
    exit 1
fi

mkdir -p "$release"
stage=$(mktemp -d "$release/.preview.XXXXXXXX")
trap 'rm -rf -- "$stage"' EXIT
trap 'exit 1' HUP INT TERM
app="$stage/Home Server Preview.app"
unset HSM_G10_HELPER_CDHASH HSM_CF_HELPER_CDHASH HSM_PVE_HELPER_CDHASH
if [ "${HSM_G10_PROFILE_SHA256+set}" = set ]; then
    sh keychain/build.sh "$stage" "$destination" "$identity" "$keychain"
    helper="$app/Contents/XPCServices/com.homeservermonitor.gpui-preview.keychain.xpc"
    helper_hash=$(/usr/bin/codesign -dvvv "$helper" 2>&1 | sed -n 's/^CDHash=//p')
    printf '%s\n' "$helper_hash" | grep -Eq '^[a-f0-9]{40}$' || exit 1
    export HSM_G10_HELPER_CDHASH="$helper_hash"
fi
if [ "$identity" != - ]; then
    sh keychain/build-cloudflare.sh "$stage" "$destination" "$identity" "$keychain"
    helper="$app/Contents/XPCServices/com.homeservermonitor.gpui-preview.cloudflare.xpc"
    helper_hash=$(/usr/bin/codesign -dvvv "$helper" 2>&1 | sed -n 's/^CDHash=//p')
    printf '%s\n' "$helper_hash" | grep -Eq '^[a-f0-9]{40}$' || exit 1
    export HSM_CF_HELPER_CDHASH="$helper_hash"
    sh keychain/build-proxmox.sh "$stage" "$destination" "$identity" "$keychain"
    helper="$app/Contents/XPCServices/com.homeservermonitor.gpui-preview.proxmox.xpc"
    helper_hash=$(/usr/bin/codesign -dvvv "$helper" 2>&1 | sed -n 's/^CDHash=//p')
    printf '%s\n' "$helper_hash" | grep -Eq '^[a-f0-9]{40}$' || exit 1
    export HSM_PVE_HELPER_CDHASH="$helper_hash"
fi
cargo build --release --locked --target-dir "$base/target"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
install -m 644 terminal-licenses.txt "$app/Contents/Resources/terminal-licenses.txt"
install -m 755 target/release/home-server-preview "$app/Contents/MacOS/home-server-preview"
cat > "$app/Contents/Info.plist" <<'PLIST'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleIdentifier</key><string>com.homeservermonitor.gpui-preview</string>
    <key>CFBundleName</key><string>Home Server Preview</string>
    <key>CFBundlePackageType</key><string>APPL</string>
    <key>CFBundleExecutable</key><string>home-server-preview</string>
    <key>CFBundleIconFile</key><string>AppIcon</string>
    <key>CFBundleShortVersionString</key><string>0.1.0</string>
    <key>CFBundleVersion</key><string>1</string>
    <key>NSHighResolutionCapable</key><true/>
</dict>
</plist>
PLIST
sdk_version=$(xcrun --sdk macosx --show-sdk-version)
if [ "${sdk_version%%.*}" -ge 26 ]; then
    # macOS가 앱 실행 전에도 아이콘 스타일에 맞는 배경을 선택한다.
    xcrun actool "$base/icons/AppIcon.icon" --compile "$app/Contents/Resources" \
        --platform macosx --target-device mac --minimum-deployment-target 11.0 \
        --app-icon AppIcon --output-partial-info-plist "$stage/icon-info.plist" \
        --output-format human-readable-text --warnings --notices >&2
    plutil -insert CFBundleIconName -string AppIcon "$app/Contents/Info.plist"
else
    install -m 644 icons/AppIcon.icns "$app/Contents/Resources/AppIcon.icns"
fi
plutil -lint "$app/Contents/Info.plist" >&2
if [ "$identity" = - ]; then
    # 전용 인증서를 등록하지 않은 Mac의 일반 데모 빌드에만 허용한다.
    /usr/bin/codesign --force --sign - "$app"
    /usr/bin/codesign --verify --strict "$app"
else
    requirement="identifier \"com.homeservermonitor.gpui-preview\" and certificate leaf = H\"$identity\""
    /usr/bin/codesign --force --options runtime --keychain "$keychain" --sign "$identity" \
        --requirements "=designated => $requirement" "$app"
    /usr/bin/codesign --verify --strict --deep -R "=$requirement" "$app"
fi

# 같은 볼륨에서 한 번에 교체한다. 성공하면 이전 번들이 임시 폴더로 옮겨진다.
xcrun swift - "$app" "$destination" <<'SWIFT'
import Darwin
import Foundation

let source = CommandLine.arguments[1]
let destination = CommandLine.arguments[2]
let exists = FileManager.default.fileExists(atPath: destination)
if exists {
    guard (try? FileManager.default.destinationOfSymbolicLink(atPath: destination)) == nil,
          Bundle(path: destination)?.bundleIdentifier == "com.homeservermonitor.gpui-preview" else {
        fputs("기존 경로가 미리보기 앱이 아니므로 교체하지 않았습니다.\n", stderr)
        exit(1)
    }
}
if renamex_np(source, destination, UInt32(exists ? RENAME_SWAP : RENAME_EXCL)) != 0 {
    perror("미리보기 앱 교체 실패")
    exit(1)
}
SWIFT
printf '%s\n' "$destination"
