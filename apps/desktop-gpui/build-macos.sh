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

cargo build --release --locked --target-dir "$base/target"
mkdir -p "$release"
stage=$(mktemp -d "$release/.preview.XXXXXXXX")
trap 'rm -rf -- "$stage"' EXIT
trap 'exit 1' HUP INT TERM
app="$stage/Home Server Preview.app"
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
codesign --force --sign - "$app"
codesign --verify --strict "$app"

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
