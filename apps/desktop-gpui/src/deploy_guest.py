"""게스트 전용 검사와 상태 제어. SSH 실행과 자동 배포 모두 deploy_g10.py 앞에 결합한다."""
OWNER = "io.hsp.owner"
RELEASE = "io.hsp.release"
CONTROLS = {"start": "시작", "stop": "중지", "redeploy": "재배포"}
CONFLICT = "같은 이름으로 관리 대상이 아닌 Docker 리소스가 있습니다. 변경하지 않았습니다."


def guest_start():
    require(GUEST_HOST and socket.gethostname().split(".")[0] == GUEST_HOST,
            "게스트 호스트 이름이 일치하지 않습니다.")
    # 사용자 타이머에서도 원격 Docker 컨텍스트나 셸의 Compose 설정을 따르지 않는다.
    for key in tuple(os.environ):
        if key.startswith(("DOCKER_", "COMPOSE_", "BUILDX_", "BUILDKIT_")):
            del os.environ[key]
    os.environ["DOCKER_CONTEXT"] = "default"
    # pct exec에서는 사용자 세션의 실행 경로가 빠질 수 있다. 기존 사용자 버스만 이용한다.
    runtime = Path("/run/user") / str(os.getuid())
    if (runtime / "bus").is_socket() and runtime.stat().st_uid == os.getuid():
        os.environ.setdefault("XDG_RUNTIME_DIR", str(runtime))
    if len(sys.argv) == 3 and sys.argv[1] == "--tick":
        handle(dict(op="tick", name=sys.argv[2]))
        return
    require(len(sys.argv) == 1, "잘못된 실행 인수입니다.")
    print("HSM-DEPLOY/1", flush=True)
    line = sys.stdin.buffer.readline(1048577)
    require(len(line) <= 1048576 and line.endswith(b"\n"), "요청 크기를 줄이세요.")
    req = json.loads(line)
    require(req["op"] != "tick", "예약된 배포만 실행할 수 있습니다.")
    if req["op"] in ("publish", "update", "pause", "rollback") or req["op"] in CONTROLS:
        print("CONFIRM", flush=True)
        require(sys.stdin.buffer.readline(4) == b"OK\n", "대상 게스트가 변경되었습니다.")
    print(json.dumps(handle(req), ensure_ascii=False))


def guest_containers():
    # 환경 변수나 전체 라벨을 수집하지 않는다. Compose 프로젝트 이름만으로 소유권을 판단하지 않는다.
    fmt = ('[{{json (.Label "com.docker.compose.project")}},{{json (.Label "io.hsp.owner")}},'
           '{{json (.Label "io.hsp.release")}},{{json .State}}]')
    data = run(["docker", "ps", "-a", "--filter", "label=com.docker.compose.project",
                "--format", fmt], "게스트 Docker 연결 및 사용 권한 확인")
    groups = {}
    for line in data.splitlines():
        project, owner, version, state = json.loads(line)
        if project.startswith("hsp-"):
            groups.setdefault(project[4:], []).append((owner, version, state))
    return groups


def guest_status(rows, spec):
    if any(not spec or not owner or owner != spec.get("owner") or version != spec["release"]
           for owner, version, _ in rows):
        return "conflict"
    if not rows:
        return "missing"
    if all(state == "running" for _, _, state in rows):
        return "running"
    if all(state in ("exited", "created") for _, _, state in rows):
        return "stopped"
    return "partial"


def guest_guard(name, owner, versions):
    # Compose의 --remove-orphans가 외부 컨테이너를 정리하지 않도록 교체와 복구 직전에 다시 검사한다.
    rows = guest_containers().get(name, [])
    require(all(tag == owner and ver in versions for tag, ver, _ in rows), CONFLICT)
    for kind in ("network", "volume"):
        names = run(["docker", kind, "ls", "--format", "{{.Name}}"], "프로젝트 리소스 확인")
        for resource in names.splitlines():
            if resource.startswith("hsp-" + name + "_"):
                tag = run(["docker", kind, "inspect", "--format",
                           '{{index .Labels "io.hsp.owner"}}', resource], "리소스 소유 확인")
                require(tag == owner, CONFLICT)
    return rows


def guest_owner(base, previous):
    # 첫 배포 실패 후 남은 데이터 볼륨도 같은 프로젝트만 재사용할 수 있다.
    marker = base / "owner.json"
    if not marker.exists() and not previous:
        write(marker, secrets.token_hex(16))
    owner = read(marker)
    require(re.fullmatch("[0-9a-f]{32}", owner)
            and (not previous or previous.get("owner") == owner), CONFLICT)
    return owner


def guest_timer_check():
    try:
        run(["systemctl", "--user", "show", "--property=Version", "--value"],
            "자동 배포 타이머 확인", timeout=10)
    except Failure:
        raise Failure("사용자 systemd에 연결할 수 없습니다. 자동 배포를 끄고 수동으로 배포하거나 "
                      "게스트의 사용자 타이머 설정을 확인하세요.") from None


def guest_model(model, spec, release):
    owner = spec["owner"]
    for service in model["services"].values():
        require(not any(service.get(k) for k in (
            "env_file", "security_opt", "userns_mode", "uts", "cgroup_parent", "label_file",
            "external_links", "sysctls", "gpus", "volumes_from", "annotations")),
            "호스트 설정과 외부 파일을 사용하는 서비스는 지원하지 않습니다.")
        require(not service.get("deploy", {}).get("labels")
                and not set(service.get("build", {})).intersection(("tags", "outputs", "cache_to", "network"))
                and all(v.get("type") in ("volume", "tmpfs") and not v.get("volume", {}).get("subpath")
                        for v in service.get("volumes", [])),
                "프로젝트 전용 빌드와 볼륨만 사용할 수 있습니다.")
        labels = service.setdefault("labels", {})
        require(not any(k.lower().startswith(("io.hsp.", "com.docker.", "traefik.", "dokploy."))
                        for k in labels), "예약된 Docker 라벨은 사용할 수 없습니다.")
        labels.update({OWNER: owner, RELEASE: release})
        if spec["kind"] in ("yaml", "compose"):
            for port in service.get("ports", []):
                published = str(port.get("published", ""))
                require(port.get("host_ip") == "127.0.0.1" and published.isdigit()
                        and 1024 <= int(published) <= 65535,
                        "게스트 Compose 포트는 127.0.0.1의 1024~65535 범위에 게시하세요.")
    # 이미지 단독 배포에서 Compose가 만드는 기본 네트워크에도 소유자를 기록한다.
    if not model.get("networks"):
        model["networks"] = {"default": {}}
    for group in ("networks", "volumes"):
        for resource in (model.get(group) or {}).values():
            require(not resource.get("driver") or resource["driver"] ==
                    ("bridge" if group == "networks" else "local"), "기본 네트워크와 로컬 볼륨만 지원합니다.")
            resource.setdefault("labels", {})[OWNER] = owner


def guest_control(name, current, action):
    require(current, "배포한 프로젝트가 없습니다.")
    base = project_path(name)
    release = current["release"]
    folder = base / release
    rows = guest_guard(name, guest_owner(base, current), {release})
    status = guest_status(rows, current)
    require(action == "redeploy" or (action == "stop" and status in ("partial", "running"))
            or (action == "start" and status in ("partial", "stopped")),
            "실행 상태가 변경되었습니다. 목록을 다시 불러오세요.")
    require(action != "stop" or not current["auto"], "자동 배포를 먼저 중지하세요.")
    now = utc()
    rev = now.strftime("%Y%m%d%H%M%S-") + secrets.token_hex(4)
    event = dict(id=rev, release=release, time=now.strftime("%Y-%m-%d %H:%M UTC"),
                 action=CONTROLS[action], status="진행 중", version=release)
    log = [event["time"] + "  " + name + "  " + event["action"]]
    write(base / rev / "event.json", event)
    try:
        # 일부만 처리된 경우에도 같은 확인이 다시 사용되지 않도록 실행 전에 세대를 변경한다.
        write(base / "current.json", dict(release=release, generation=rev, auto=current["auto"]))
        if action == "redeploy":
            activate(name, folder, log, force=True)
        else:
            run(compose(name, folder) + [action], "컨테이너 " + CONTROLS[action], log, 150)
        after = guest_status(guest_containers().get(name, []), current)
        require(after == ("stopped" if action == "stop" else "running"),
                "실행 상태를 확인하지 못했습니다. Docker 화면에서 확인하세요.")
        event["status"] = "성공"
    except Exception as error:
        event["status"] = "실패"
        log.append(str(error) if isinstance(error, Failure) else "서버 실행 환경을 확인하세요.")
    finally:
        write(base / rev / "log.json", redact(log, current["env"].values()))
        write(base / rev / "event.json", event)
    return dict(message=name + " · " + event["action"] + " " + event["status"],
                log=read(base / rev / "log.json"), projects=projects())
