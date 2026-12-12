#!/usr/bin/env bash
# Codex Cloud · Node 24, npm. 작업 복사본에서만 웹 테스트 도구를 설치합니다.
set -euo pipefail
cd "$(dirname "$0")"
export CI=1 EXPO_NO_TELEMETRY=1
tmp=$(mktemp -d)
mkdir -p "$tmp/apps/mobile" "$tmp/apps/desktop/src"
cp -R src assets App.tsx index.ts app.json tsconfig.json package*.json cloud-ui.cjs "$tmp/apps/mobile/"
cp ../desktop/src/types.ts "$tmp/apps/desktop/src/"
cd "$tmp/apps/mobile"
echo "결과 폴더 $tmp"
npm ci --no-audit --no-fund
npm run typecheck
for platform in ios android; do
  ./node_modules/.bin/expo export --platform "$platform" --output-dir "dist-$platform" --max-workers 2
  echo "PASS $platform JS 번들 생성"
done

# 실제 보안 저장소와 통신은 네이티브 빌드에만 사용합니다.
npm install --no-save --no-audit --no-fund react-dom@19.3.0 react-native-web@~0.21.4 @expo/metro-runtime@~58.0.18 playwright@1
cat > src/profiles.web.ts <<'TS'
export async function loadProfiles() { return { profiles: [], active: null }; }
export function saveDirectory() { throw new Error('데모에서 저장 호출'); }
export const addProfile = saveDirectory, removeProfile = saveDirectory;
TS
./node_modules/.bin/expo export --platform web --output-dir dist --max-workers 2
if [[ -z "${CHROMIUM_PATH:-}" ]]; then
  export CHROMIUM_PATH=$(command -v chromium || command -v chromium-browser || command -v google-chrome || true)
fi
if [[ -z "$CHROMIUM_PATH" ]]; then
  ./node_modules/.bin/playwright install chromium --only-shell
fi
node cloud-ui.cjs "$tmp"
