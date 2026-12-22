#!/bin/sh
# build-macos.sh에서 앱을 교체하기 전에 호출한다. 결과는 서명 검증을 마친 XPC 번들이다.
set -eu
stage=$1
destination=$2
identity=$3
keychain=$4
service=com.homeservermonitor.gpui-preview.cloudflare
relative="Contents/XPCServices/$service.xpc"
old="$destination/$relative"
helper="$stage/Home Server Preview.app/$relative"
executable="Home Server Cloudflare Helper"
requirement="identifier \"$service\" and certificate leaf = H\"$identity\""

# 앱 소스 수정이나 Xcode 업데이트만으로 사용자의 키체인 승인이 초기화되지 않게 한다.
sources=$(shasum -a 256 keychain/cloudflare.m keychain/build-cloudflare.sh)
inputs=$(printf '%s\n' "$sources" "$identity" "$(uname -m)" | shasum -a 256 | cut -d' ' -f1)
mkdir -p "$(dirname "$helper")"
if [ -e "$old" ] || [ -L "$old" ]; then
    [ -d "$old" ] && [ ! -L "$old" ] || exit 1
    /usr/bin/codesign --verify --strict -R "=$requirement" "$old"
    previous=$(plutil -extract HSMBuildInputs raw -o - "$old/Contents/Info.plist")
    if [ "$previous" = "$inputs" ]; then
        /usr/bin/ditto "$old" "$helper"
        echo '기존 Cloudflare 키체인 보조 프로그램 재사용' >&2
    fi
fi
if [ ! -d "$helper" ]; then
    echo 'Cloudflare 키체인 보조 프로그램 빌드 · 첫 실행 시 키체인 승인이 필요할 수 있습니다.' >&2
    mkdir -p "$helper/Contents/MacOS"
    cat > "$helper/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0"><dict>
    <key>CFBundleIdentifier</key><string>$service</string>
    <key>CFBundleExecutable</key><string>$executable</string>
    <key>CFBundleName</key><string>$executable</string>
    <key>CFBundlePackageType</key><string>XPC!</string>
    <key>CFBundleVersion</key><string>1</string>
    <key>HSMBuildInputs</key><string>$inputs</string>
    <key>XPCService</key><dict>
        <key>ServiceType</key><string>Application</string>
        <!-- 사용자 로그인 키체인에서 최초 승인창을 표시하려면 앱의 세션이 필요하다. -->
        <key>JoinExistingSession</key><true/>
    </dict>
</dict></plist>
PLIST
    cat > "$stage/cloudflare-pins.h" <<PINS
#define HSM_APP_REQUIREMENT "identifier \"com.homeservermonitor.gpui-preview\" and certificate leaf = H\"$identity\""
PINS
    xcrun clang -fobjc-arc -fblocks -O2 -mmacosx-version-min=12.0 \
        -include "$stage/cloudflare-pins.h" keychain/cloudflare.m -framework Foundation -framework Security \
        -o "$helper/Contents/MacOS/$executable"
    /usr/bin/codesign --options runtime --keychain "$keychain" --sign "$identity" "$helper"
fi
/usr/bin/codesign --verify --strict -R "=$requirement" "$helper"
[ "$(plutil -extract HSMBuildInputs raw -o - "$helper/Contents/Info.plist")" = "$inputs" ]
