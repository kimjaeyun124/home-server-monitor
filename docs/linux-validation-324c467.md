# Home Server Monitor Linux 설치 및 서비스 자동 시작 검증

2026년 12월 13일 · [제품 코드 324c467](https://github.com/kimjaeyun124/home-server-monitor/tree/324c467d218b45e7a4d7b775fc4e21354f70b72c) · [테스트 전용 브랜치](https://github.com/kimjaeyun124/home-server-monitor/tree/test/linux-boot-324c467)

**AMD64와 ARM64 모두 설치, 재설치, 자동 시작, 장애 복구를 통과했습니다. Docker 엔진 API 1.48 환경에서는 실행 중인 컨테이너를 조회하지 못했습니다.** Docker 모니터링이 필요한 환경에는 이 문제를 수정하고 실제 엔진으로 다시 검증한 뒤 배포할 것을 권장합니다.

## 범위와 실행 환경

비공개 GitHub Actions에서 제품 코드 `324c467`을 대상으로 항목별로 실행한 결과를 정리했습니다. 실제 홈서버, 도메인, 기존 계정에는 연결하지 않았습니다.

- Ubuntu 24.04 게스트, 커널 6.8.0-147-generic, PID 1은 systemd입니다. QEMU 게스트에는 네트워크 카드를 연결하지 않았으며 루프백에서 통신했습니다.
- 동일한 디스크로 가상 머신을 두 번 부팅했습니다. 첫 부팅에서 서비스를 설치·활성화했습니다. 두 번째 부팅에서는 시작 명령 없이 서비스 상태, 소유자와 조회자 로그인, 서버 지표와 파일 권한을 확인했습니다.
- 초기 검증 도구의 브라우저 Origin 설정과 종료 신호 처리 오류를 수정했습니다. VM의 cloud-init과 네트워크 대기는 테스트 디스크에서만 끄고, 부팅 절차를 디스크의 별도 systemd 유닛으로 실행했습니다. ARM64는 전용 실행기에서 QEMU로 검증했습니다. 아래 시점은 VM 로그에 기록된 값으로 실기기 부팅 시간과 차이가 있을 수 있습니다.
- Docker 엔진과 컨테이너 조회는 GitHub AMD64 임시 실행기에서 별도로 검증했습니다. VM 안에서는 Docker 프록시 프로세스 및 소켓의 기동을 확인했습니다.

## 판정

| 검증 항목 | 결과 | 확인한 내용 |
|---|---|---|
| [Go 테스트와 정적 검사](https://github.com/kimjaeyun124/home-server-monitor/actions/runs/49099573331/job/151034356990) | 통과 | 테스트가 있는 8개 패키지에서 go test -race, 전체 go vet 성공 |
| 패키지 무결성 | 통과 | 배포본 2종과 CI의 실행 파일 6개 SHA-256 일치 |
| 웹 단독 설치 | 통과 | 서버 0대, 소유자 등록, 사전 초대 수락 |
| 에이전트 추가 | 통과 | 기본 설치, 프록시 추가, systemd 유닛 4개 검증 |
| 잘못된 설정 처리 | 통과 | 에이전트 토큰 누락 거부, 기존 웹 응답 유지 |
| 권한 분리 | 통과 | 새 서버 비공개, 권한 부여 후 조회, 조회자의 팀 관리와 컨테이너 제어 403 |
| 재설치 | 통과 | 웹 설정, 에이전트 토큰, 서버 목록 보존 |
| 재부팅 | 통과 | 웹, 에이전트, 프록시 자동 기동, 로그인과 지표 조회 200 |
| 웹 장애 복구 | 통과 | 테스트용 웹의 주 프로세스 종료 후 새 PID와 HTTP 응답 확인 |
| 실제 Docker 목록 조회 | 실패 | API 버전 협상 오류로 실행 중인 컨테이너를 발견하지 못함 |

### [AMD64 부팅 검증](https://github.com/kimjaeyun124/home-server-monitor/actions/runs/49102477735/job/151043538374)

- 첫 부팅 ID `fb07916f-f9f8-458b-b000-4918b3f6cdb2`
- 두 번째 부팅 ID `a992eb6b-a631-4bd9-b2e2-cab9f30ef4ae`
- 웹 장애 복구 시 PID가 608에서 860로 바뀌고 HTTP 응답이 복구됐습니다.

| 서비스 | 두 번째 부팅 상태 | PID | 부팅 후 활성화 시점 |
|---|---|---:|---:|
| home-server-monitor-web | enabled / active | 608 | 58.935초 |
| home-server-monitor-agent | enabled / active | 607 | 58.648초 |
| home-server-monitor-docker-proxy | enabled / active | 606 | 58.371초 |

### [ARM64 부팅 검증](https://github.com/kimjaeyun124/home-server-monitor/actions/runs/49105736719/job/151053804970)

- 첫 부팅 ID `6afa0924-920b-430a-af06-b363e347f934`
- 두 번째 부팅 ID `b709b311-dd18-4b50-9a32-413751812218`
- 웹 장애 복구 시 PID가 561에서 815로 바뀌고 HTTP 응답이 복구됐습니다.

| 서비스 | 두 번째 부팅 상태 | PID | 부팅 후 활성화 시점 |
|---|---|---:|---:|
| home-server-monitor-web | enabled / active | 561 | 199.703초 |
| home-server-monitor-agent | enabled / active | 560 | 197.119초 |
| home-server-monitor-docker-proxy | enabled / active | 559 | 194.660초 |

## Docker 조회 실패 근거

[AMD64 Docker 진단 로그](https://github.com/kimjaeyun124/home-server-monitor/actions/runs/49100374601/job/151036878342)에서 임시 컨테이너의 상태는 running이었습니다. 프록시의 `GET /_ping`은 200이었지만 `API-Version` 헤더가 없었습니다. [프록시 응답 코드](https://github.com/kimjaeyun124/home-server-monitor/blob/324c467/agent/internal/dockerproxy/proxy.go#L263-L269)는 Content-Type만 복사합니다. 프로젝트가 사용한 Moby 클라이언트 v0.6.2는 이 경우 최대 버전인 1.56을 선택합니다.

| 요청 | 결과 |
|---|---|
| 프록시를 통한 `/v1.56/containers/json?all=1` | HTTP 400 |
| 프록시를 통한 `/v1.48/containers/json?all=1` | HTTP 200, 테스트 컨테이너 발견 |
| 에이전트 `/api/v1/docker/containers` | HTTP 200, available=false, 컨테이너 0개 |

권장 수정은 프록시가 정상적인 Docker 핑 응답의 API-Version을 전달하도록 하는 것입니다. 엔진 버전을 1.48로 고정하지 않고 클라이언트가 지원 범위에서 버전을 협상하도록 합니다. 수정 후 실제 엔진에서 읽기 전용 상태와 목록 조회를 함께 재검증해야 합니다. 이 테스트에서 실제 컨테이너 제어나 홈서버 외부 접속은 수행하지 않았습니다.

## 실행 파일 대조

| 실행 파일 | SHA-256 |
|---|---|
| home-server-monitor-linux-amd64/bin/home-server-monitor-agent | `5ca18ced024ee18def9dbddf7191eb8691b9b6f37c342174607944e79572ee9a` |
| home-server-monitor-linux-amd64/bin/home-server-monitor-docker-proxy | `3a36b53954df04fe8dca2ea74fd89c882b0f210554cf5994f4aa0c0b0d69b90b` |
| home-server-monitor-linux-amd64/bin/home-server-monitor-web | `39b35dcdc0288cdb4cb1351c44f9d49c971c10b8ff3cdeaa0e883859d37de5dc` |
| home-server-monitor-linux-arm64/bin/home-server-monitor-agent | `cf214b3476b97d6654800920aeed92cfebeb2f143792adcccd4d248f1f85214d` |
| home-server-monitor-linux-arm64/bin/home-server-monitor-docker-proxy | `c0396877efc7f0355cd25824f3b58789f7be1b2536c3fcb6e394fd5ec302a3e6` |
| home-server-monitor-linux-arm64/bin/home-server-monitor-web | `2b68df7fbff40f2c5e0d558c8462bd95ebac65c1660f91109a56966e8eeb391d` |

[검증 로그 발췌](linux-validation-324c467.txt)에는 테스트 판정에 필요한 출력과 각 작업의 링크만 담았습니다.
