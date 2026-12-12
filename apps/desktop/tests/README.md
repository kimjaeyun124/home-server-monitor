# 시험 도구 (Docker 화면 · 명령 입력줄)

앱 코드(`src/`, `src-tauri/`)와 따로 두는 확인용 도구입니다. 앱 빌드에는 들어가지 않습니다.

## 브라우저 스모크 (`tests/browser`)

Chrome(puppeteer-core)에서 앱 화면을 띄워 보되(시험마다 저장소가 따로인 새 브라우저 환경에서 시작합니다), Tauri와 에이전트는 `shim.js`가 가짜로 대신합니다(같은 샘플 데이터, 흔들리는 데이터 · 느린 시계 · 가짜 `docker_console_*` 포함). **화면의 동작**을 확인하는 시험이고, 실제 서버 · 실제 WKWebView는 쓰지 않습니다.

```bash
# 1) 개발 서버(127.0.0.1:1420)를 띄웁니다. 시험 중에는 src를 고치지 마세요(HMR이 페이지를 다시 읽습니다).
cd apps/desktop && npm run dev -- --host 127.0.0.1
# 2) 다른 터미널에서
cd apps/desktop/tests/browser && npm install && npm run all
```

| 스크립트 | 확인하는 것 |
| --- | --- |
| `smoke-mac-features.mjs` | 개요의 가동 시간, 그래프 시점 고정 및 키보드 이동, OS 유형 저장, 컨테이너 시작 확인 |
| `smoke-connection.mjs` | 기록과 연결 티켓이 늦게 도착할 때 서버 전환 및 재연결 |
| `smoke-redesign.mjs` | Docker 화면: 요약 줄 · 표 칸 · 작업 단추 호버 · 정렬 · 필터 · 검색 · 접이식 순위 · 카드 배치 · 상태별 화면 · 다크 모드 |
| `smoke-console.mjs` | 명령 입력줄: 출력 모으기 · 자동 완성 · 읽기/변경/위험/막힘 · 스트리밍 · 중지 · 기록 · 필터 · 켜기 안내 · 설정 스위치 |
| `smoke-scroll.mjs` | 갱신 · 출력 패널 · 순위 접기/펼치기에서 보던 위치가 유지되는지(스크롤 보정) |
| `smoke-restart.mjs` | 서버 재시동 · Docker 엔진 응답 없음 · 앱을 켰는데 서버에 못 닿음: 마지막으로 본 목록 · 안내 · 복구 · 저장 기록 정리 |
| `smoke-simple.mjs` | 단순하게 다듬은 개요 · 컨테이너 상세 · 설정(서버) |

스크린샷은 `HSM_SHOTS`(기본 `$TMPDIR/hsm-shots`)에 저장됩니다. Chrome은 `/Applications/Google Chrome.app`을 씁니다.

주의: Chrome은 WebKit이 아니므로 **스크롤이 0으로 날아가던 문제(CSS 컨테이너 쿼리, WKWebView 전용)** 자체는 여기서 재현되지 않습니다. 그 문제는 실제 앱에서 확인했습니다(`docs/architecture.md`의 ‘화면 갱신 중 스크롤 위치’).

## 실제 ssh 확인 (`tests/e2e-console-ssh.sh`)

이 Mac의 실제 `/usr/bin/ssh`로 임시 loopback `sshd`(127.0.0.1:22722, 임시 키 · 임시 ssh-agent)에 접속해 가짜 `docker`로 명령 입력줄의 서버 쪽 경로를 확인합니다: 인자 전달(공백 · 따옴표 · `$(id)` · `;` · 한글 · `~/`), 종료 코드, 중간에 끊기지 않음, **중지하면 서버의 `docker logs -f`가 끝남**, docker 없음 · 연결 거부 안내. `~/.ssh/known_hosts`에 임시 항목을 더했다가 끝나면 복원하고 체크섬을 확인하며, 실제 서버 · Tailscale에는 접속하지 않습니다.

```bash
apps/desktop/tests/e2e-console-ssh.sh
```
