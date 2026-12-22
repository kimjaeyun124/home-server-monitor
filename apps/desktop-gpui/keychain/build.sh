#!/bin/sh
# build-macos.sh에서 앱을 교체하기 전에 호출한다. 결과는 서명 검증을 마친 XPC 번들이다.
set -eu
stage=$1
destination=$2
identity=$3
keychain=$4
service=com.homeservermonitor.gpui-preview.keychain
relative="Contents/XPCServices/$service.xpc"
old="$destination/$relative"
helper="$stage/Home Server Preview.app/$relative"
executable="Home Server Keychain Helper"
requirement="identifier \"$service\" and certificate leaf = H\"$identity\""
pin=$HSM_G10_PROFILE_SHA256
if [ "${#pin}" -ne 64 ] || ! printf '%s\n' "$pin" | grep -Eq '^[0-9a-f]{64}$'; then
    echo 'G10 프로필 설정을 확인하세요.' >&2
    exit 1
fi

# 앱 소스 수정이나 Xcode 업데이트만으로 사용자의 키체인 승인이 초기화되지 않게 한다.
sources=$(shasum -a 256 keychain/service.m keychain/build.sh)
inputs=$(printf '%s\n' "$sources" "$identity" "$pin" "$(uname -m)" | shasum -a 256 | cut -d' ' -f1)
mkdir -p "$(dirname "$helper")"
if [ -e "$old" ] || [ -L "$old" ]; then
    [ -d "$old" ] && [ ! -L "$old" ] || exit 1
    /usr/bin/codesign --verify --strict -R "=$requirement" "$old"
    previous=$(plutil -extract HSMBuildInputs raw -o - "$old/Contents/Info.plist")
    if [ "$previous" = "$inputs" ]; then
        /usr/bin/ditto "$old" "$helper"
        echo '기존 G10 키체인 보조 프로그램 재사용' >&2
    fi
fi
if [ ! -d "$helper" ]; then
    echo 'G10 키체인 보조 프로그램 빌드 · 첫 실행 시 키체인 승인이 필요할 수 있습니다.' >&2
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
    # 컴파일러 명령행에 개인용 프로필 지문을 전달하지 않는다.
    cat > "$stage/pins.h" <<PINS
#define HSM_PROFILE_DIGEST "$pin"
#define HSM_APP_REQUIREMENT "identifier \"com.homeservermonitor.gpui-preview\" and certificate leaf = H\"$identity\""
PINS
    xcrun clang -fobjc-arc -fblocks -O2 -mmacosx-version-min=12.0 \
        -include "$stage/pins.h" keychain/service.m -framework Foundation -framework Security \
        -o "$helper/Contents/MacOS/$executable"
    /usr/bin/codesign --options runtime --keychain "$keychain" --sign "$identity" "$helper"
fi
/usr/bin/codesign --verify --strict -R "=$requirement" "$helper"
[ "$(plutil -extract HSMBuildInputs raw -o - "$helper/Contents/Info.plist")" = "$inputs" ]
