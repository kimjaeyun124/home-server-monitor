"""게스트 전용 검사와 상태 제어. SSH 실행과 자동 배포 모두 deploy_g10.py 앞에 결합한다."""
import stat


OWNER = "io.hsp.owner"
RELEASE = "io.hsp.release"
CONTROLS = {"start": "시작", "stop": "중지", "redeploy": "재배포"}
CONFLICT = "같은 이름으로 관리 대상이 아닌 Docker 리소스가 있습니다. 변경하지 않았습니다."
PROXY_CONFLICT = "전용 프록시 설정이 다릅니다. 다른 도메인과 Caddy 설정을 확인하세요."
VM_SUDO = globals().get("VM_SUDO")  # None은 LXC, bool은 앱에서 확인한 VM의 실행 방식
SUDO_DOCKER = ["/usr/bin/sudo", "-n", "/usr/bin/docker", "--context", "default"]


def vm_docker_access(listing):
    # 조회할 때만 권한을 선택한다. 배포·복구·타이머는 검토한 방식으로만 실행한다.
    use_sudo = not listing and VM_SUDO
    while True:
        cmd = SUDO_DOCKER if use_sudo else ["docker", "--context", "default"]
        try:
            probe = subprocess.run(cmd + ["ps", "-q", "-n", "1"], stdin=subprocess.DEVNULL,
                                   stdout=subprocess.DEVNULL, stderr=subprocess.PIPE,
                                   env={**os.environ, "LC_ALL": "C"}, timeout=10)
        except FileNotFoundError:
            raise Failure("VM의 sudo 설치와 Docker 경로를 확인하세요." if use_sudo else
                          "VM에 docker 명령이 없습니다. Docker 설치와 실행 경로를 확인하세요.") from None
        except subprocess.TimeoutExpired:
            raise Failure("VM Docker 연결 시간이 초과됐습니다. 엔진 상태를 확인하세요.") from None
        if probe.returncode == 0:
            return use_sudo
        error = probe.stderr.decode(errors="replace").lower()
        denied = ("dial unix /var/run/docker.sock: connect: permission denied" in error or
                  re.search(r"permission denied while trying to connect [^\n]*unix:///var/run/docker\.sock(:|\s|$)", error))
        if not use_sudo and denied:
            require(listing, "Docker 권한이 변경됐습니다. 프로젝트 목록을 새로고침하고 다시 확인하세요.")
            use_sudo = True
            continue
        if use_sudo and (denied or "sudo:" in error):
            raise Failure("VM의 Docker 소켓 접근이 거부됐습니다. 비밀번호 없는 sudo 권한을 확인하세요.")
        raise Failure("VM의 로컬 Docker 엔진에 연결할 수 없습니다. 엔진 상태를 확인하세요.")


def vm_deploy_check(listing=False):
    global VM_SUDO
    VM_SUDO = vm_docker_access(listing)
    # 설정을 기록하거나 이미지를 가져오기 전에 실제 Compose 플러그인과 엔진 접근을 확인한다.
    run(["docker", "compose", "ls", "-q"], "VM의 Docker Compose 설치 및 실행 권한 확인", timeout=15)


def guest_docker_command(args, model, cleanup=None):
    # 원본 YAML 해석과 레지스트리 조회는 SSH 사용자로 유지한다.
    if args[1:3] == ["buildx", "imagetools"] or args[-4:] == ["config", "--format", "json", "--no-env-resolution"]:
        return args, None
    if args[1:3] == ["compose", "-p"]:
        require(len(args) >= 11 and args[4] == "--project-directory" and args[6] == "--env-file"
                and args[8] == "-f" and args[10] in ("build", "up", "down", "start", "stop"),
                "지원하지 않는 Compose 작업입니다.")
        # sudo가 원본이나 사용자 지정 환경 파일을 다시 열지 않도록 앱의 고정 모델만 전달한다.
        frozen = Path(args[9])
        require(frozen.name == "frozen.json" and frozen.parent.parent.parent == PROJECTS
                and args[3] == "hsp-" + frozen.parent.parent.name
                and args[5] == str(frozen.parent / "src") and re.fullmatch(REV, frozen.parent.name),
                "배포 프로젝트와 Compose 경로를 다시 확인하세요.")
        command = SUDO_DOCKER + args[1:6] + ["--env-file", "/dev/null", "-f", "-"] + args[10:]
        return command, model if model is not None else frozen.read_bytes()
    # 이름이 같은 새 프록시에 작업을 보내지 않도록 검증한 ID와 고정 명령만 허용한다.
    if cleanup and cleanup[0] == "proxy":
        target = cleanup[1]
        require(re.fullmatch("[0-9a-f]{64}", target)
                and args in (["docker", "rm", "-f", target], ["docker", "start", target],
                             caddy_reload(target), caddy_ready(target)),
                PROXY_CONFLICT)
        return SUDO_DOCKER + args[1:], None
    # 추가 삭제는 서버에서 다시 확인한 이름 하나만 허용한다. 강제 삭제나 일괄 정리는 하지 않는다.
    if args[1:3] == ["volume", "rm"]:
        require(len(args) == 4 and cleanup == ("volume", args[3])
                and re.fullmatch(f"hsp-{NAME}_[a-zA-Z0-9._-]+", args[3]), CONFLICT)
        return SUDO_DOCKER + args[1:], None
    if args[1] in ("stop", "rm") or args[1:3] == ["network", "rm"]:
        ids = args[3:] if args[1] == "network" else args[2:]
        require(ids and all(re.fullmatch("[0-9a-f]{64}", item) for item in ids), CONFLICT)
        return SUDO_DOCKER + args[1:], None
    if args[1:4] == ["image", "rm", "--no-prune"]:
        require(len(args) == 5 and (re.fullmatch(f"hsp-{NAME}-s[0-9]+:{REV}", args[4])
                or (cleanup == ("image", args[4]) and guest_local_tag(args[4]) == args[4])), CONFLICT)
        return SUDO_DOCKER + args[1:], None
    require(args[1] in ("ps", "pull", "tag", "inspect")
            or args[1:4] == ["image", "ls", "--no-trunc"]
            or args[1:3] in (["image", "inspect"], ["compose", "version"], ["compose", "ls"])
            or (args[1] in ("network", "volume") and args[2] in ("ls", "inspect"))
            or (args[1] == "run" and args[2:4] == ["--name", ROUTER]),
            "지원하지 않는 Docker 배포 작업입니다.")
    return SUDO_DOCKER + args[1:], None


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
    if req["op"] in ("publish", "update", "pause", "rollback", "delete") or req["op"] in CONTROLS:
        print("CONFIRM", flush=True)
        require(sys.stdin.buffer.readline(4) == b"OK\n", "대상 게스트가 변경되었습니다.")
    if VM_SUDO is not None and req["op"] in ("list", "publish", "update", "rollback", "delete",
                                           "deletepreview", *CONTROLS):
        vm_deploy_check(listing=req["op"] == "list")
    result = handle(req)
    if "projects" in result:
        result["docker_sudo"] = bool(VM_SUDO)
    print(json.dumps(result, ensure_ascii=False))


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


def guest_delete_path(base):
    home = Path.home()
    require(base.is_dir() and base.resolve() == home.resolve() / base.relative_to(home)
            and not base.is_mount() and base.stat().st_uid == os.getuid(), CONFLICT)


def guest_delete_files(base, req):
    # 앱의 배포 폴더만 허용한다. 링크를 따라 다른 프로젝트의 상태를 읽지 않는다.
    guest_delete_path(base)
    events = []
    for item in base.iterdir():
        require(not item.is_symlink() and item.stat().st_uid == os.getuid(), CONFLICT)
        if item.is_file():
            require(item.name in ("current.json", "owner.json", "watch.py", "last-attempt.json"), CONFLICT)
            continue
        require(item.is_dir() and re.fullmatch(REV, item.name) and not item.is_mount(), CONFLICT)
        for file in item.iterdir():
            require(not file.is_symlink() and file.stat().st_uid == os.getuid(), CONFLICT)
            if file.name == "src":
                require(file.is_dir() and not file.is_mount(), CONFLICT)
            else:
                require(file.is_file() and file.name in ("event.json", "log.json", "spec.json",
                        "vars.env", "frozen.json", "ids.json"), CONFLICT)
        path = item / "event.json"
        require(path.is_file(), CONFLICT)
        events.append(path)
    require(events and (base / "owner.json").is_file(), CONFLICT)
    latest = max(events, key=lambda path: path.stat().st_mtime_ns)
    event = read(latest)
    require(event["id"] == latest.parent.name == req.get("last_event")
            and event["status"] in ("성공", "실패"), "최근 배포 이력이 바뀌었습니다. 목록을 새로고침하세요.")
    current = None
    if (base / "current.json").is_file():
        release = read(base / "current.json")["release"]
        require(re.fullmatch(REV, release) and (base / release / "spec.json").is_file(), CONFLICT)
        current = active(base)
        require(not current["auto"], "삭제 전에 자동 배포를 중지하세요.")
    else:
        require(all(read(path)["status"] == "실패" for path in events), CONFLICT)
    require(req.get("generation") == (current["generation"] if current else ""),
            "배포 상태가 바뀌었습니다. 목록을 새로고침하세요.")
    return current


def guest_delete_resources(name, owner, release):
    # 이름 기반의 일괄 삭제 대신 소유자와 버전을 대조한 불변 ID만 사용한다.
    guest_guard(name, owner, {release} if release else set())
    project = "hsp-" + name
    selector = "label=com.docker.compose.project=" + project
    fmt = ('[{{json .ID}},{{json (.Label "com.docker.compose.project")}},'
           '{{json (.Label "io.hsp.owner")}},{{json (.Label "io.hsp.release")}}]')
    rows = run(["docker", "ps", "-a", "--no-trunc", "--filter", selector, "--format", fmt],
               "삭제할 컨테이너 확인")
    containers = []
    for row in rows.splitlines():
        cid, group, tag, version = json.loads(row)
        require(release and (group, tag, version) == (project, owner, release)
                and re.fullmatch("[0-9a-f]{64}", cid), CONFLICT)
        containers.append(cid)
    names = run(["docker", "network", "ls", "--filter", selector, "--format", "{{.Name}}"],
                "삭제할 네트워크 확인")
    networks = []
    for network in names.splitlines():
        require(network.startswith(project + "_"), CONFLICT)
        fmt = ('[{{json .Id}},{{json (index .Labels "com.docker.compose.project")}},'
               '{{json (index .Labels "io.hsp.owner")}},{{json .Containers}}]')
        nid, group, tag, attached = json.loads(run(
            ["docker", "network", "inspect", "--format", fmt, network], "전용 네트워크 사용 확인"))
        require((group, tag) == (project, owner) and re.fullmatch("[0-9a-f]{64}", nid), CONFLICT)
        require(set(attached or {}).issubset(containers), "다른 컨테이너가 연결된 네트워크는 삭제할 수 없습니다.")
        networks.append(nid)
    return containers, networks


def guest_delete_tags(name, base):
    # 배포 전용 태그가 다른 이미지에 재사용됐으면 중지 전 차단한다.
    tagged = {}
    for path in base.glob("*/ids.json"):
        for index, image in enumerate(read(path).values()):
            if image is None:  # 중간에 실패한 준비에서 생성이 확인되지 않은 서비스
                continue
            require(isinstance(image, str) and re.fullmatch("sha256:[0-9a-f]{64}", image), CONFLICT)
            tagged[f"hsp-{name}-s{index}:{path.parent.name}"] = image
    if not tagged:
        return {}
    images = run(["docker", "image", "ls", "--no-trunc", "--format", "{{.Repository}}:{{.Tag}} {{.ID}}"],
                 "배포 이미지 태그 확인")
    result = {}
    for line in images.splitlines():
        tag, identity = line.split()
        if tag in tagged:
            require(identity == tagged[tag], "배포 이미지 태그가 변경됐습니다. Docker에서 확인하세요.")
            result[tag] = identity
    return result


def guest_delete_volumes(base, owner, containers):
    project = "hsp-" + base.name
    # Compose가 실제로 사용한 구성과 Docker의 두 소유권 라벨이 모두 일치해야 한다.
    declared = set()
    for path in base.glob("*/frozen.json"):
        for key, spec in (read(path).get("volumes") or {}).items():
            if (not spec.get("external") and not spec.get("driver_opts")
                    and (spec.get("labels") or {}).get(OWNER) == owner):
                declared.add(key)
    names = run(["docker", "volume", "ls", "--filter", "label=com.docker.compose.project=" + project,
                 "--format", "{{.Name}}"], "데이터 볼륨 목록 확인")
    fmt = ('[{{json .Driver}},{{json .CreatedAt}},{{json (index .Labels "com.docker.compose.project")}},'
           '{{json (index .Labels "com.docker.compose.volume")}},{{json (index .Labels "io.hsp.owner")}},'
           '{{json .Options}}]')
    volumes = {}
    for name in names.splitlines():
        require(name.startswith(project + "_") and re.fullmatch("[a-zA-Z0-9._-]+", name), CONFLICT)
        driver, created, group, key, tag, options = json.loads(run(
            ["docker", "volume", "inspect", "--format", fmt, name], "데이터 볼륨 소유 확인"))
        require(group == project and tag == owner and key in declared and name == project + "_" + key
                and driver == "local" and not options and created, "소유권을 확인할 수 없는 볼륨이 있습니다.")
        users = run(["docker", "ps", "-aq", "--no-trunc", "--filter", "volume=" + name],
                    "데이터 볼륨 사용 확인")
        require(set(users.splitlines()).issubset(containers), "다른 컨테이너가 사용하는 볼륨은 삭제할 수 없습니다.")
        volumes[name] = created
    return volumes


def guest_local_tag(image):
    # 다이제스트 참조나 이미지 ID로 지우면 여러 태그에 영향을 줄 수 있다.
    tag = image.removeprefix("docker.io/").removeprefix("library/")
    if (not re.fullmatch(IMAGE, tag, re.ASCII) or "@" in tag or not tag[0].isalnum()
            or tag.startswith("sha256:") or re.fullmatch("[a-f0-9]{12,64}", tag)
            or re.fullmatch(f"hsp-{NAME}-s[0-9]+:{REV}", tag)):
        return None
    return tag if ":" in tag.rsplit("/", 1)[-1] else tag + ":latest"


def guest_source_images(base, owner):
    # 삭제 요청에서 임의의 이미지명을 받지 않는다. 서비스별로 고정해 둔 이미지 ID를 사용한다.
    sources = {}
    for path in base.glob("*/spec.json"):
        spec = read(path)
        require(spec.get("owner") == owner, CONFLICT)
        ids = read(path.parent / "ids.json")
        for service, origin in spec.get("images", {}).items():
            image = origin["image"]
            identity = ids[service]
            require(re.fullmatch("sha256:[0-9a-f]{64}", identity), CONFLICT)
            sources.setdefault(guest_local_tag(image) or image, set()).add(identity)
    return sources


def guest_source_candidates(sources):
    # 다이제스트와 이미지 ID는 사전 조회에서도, 정리 결과에서도 로컬 태그 후보가 아니다.
    return [tag for tag in sources if guest_local_tag(tag) == tag]


def guest_remove_sources(sources):
    # 프로젝트 전용 태그가 정리된 뒤에도 다른 참조나 사용자가 있으면 원본은 보존한다.
    removed = 0
    for tag, ids in sources.items():
        if guest_local_tag(tag) != tag:
            continue
        rows = run(["docker", "image", "ls", "--no-trunc", "--format", "{{.Repository}}:{{.Tag}} {{.ID}}"],
                   "원본 이미지 사용 확인")
        tags = dict(row.split() for row in rows.splitlines())
        identity = tags.get(tag)
        if identity not in ids or any(v == identity and k != tag for k, v in tags.items()):
            continue
        if run(["docker", "ps", "-aq", "--no-trunc", "--filter", "ancestor=" + identity],
               "다른 컨테이너의 이미지 사용 확인"):
            continue
        if run(["docker", "image", "inspect", tag, "--format", "{{.Id}}"], "원본 태그 재확인") != identity:
            continue
        run(["docker", "image", "rm", "--no-prune", tag], "로컬 원본 이미지 삭제", cleanup=("image", tag))
        removed += 1
    return removed


def guest_preview_names(names):
    # 두 목록의 이름을 모두 보내도 기존 SSH 응답 한도(4 MiB) 안에 들어오도록 제한한다.
    require(len(names) <= 4096, CONFLICT)
    require(all(1 <= len(name) <= 255 and name.isascii() for name in names), CONFLICT)
    return dict(total=len(names), names=sorted(names))


def guest_delete_preview_data(req, base):
    name = base.name
    current = guest_delete_files(base, req)
    owner = read(base / "owner.json")
    require(re.fullmatch("[0-9a-f]{32}", owner)
            and (not current or current.get("owner") == owner), CONFLICT)
    containers, networks = guest_delete_resources(name, owner, current["release"] if current else None)
    tags = guest_delete_tags(name, base)

    # 선택 항목의 검사 실패는 대상이 0개인 경우와 구분하고, 부분 목록은 보내지 않는다.
    try:
        volumes = guest_delete_volumes(base, owner, containers)
        require(all(re.fullmatch(f"hsp-{name}_[a-zA-Z0-9._-]+", volume) for volume in volumes), CONFLICT)
        volumes = guest_preview_names(volumes)
    except (Failure, OSError, ValueError, LookupError, TypeError, AttributeError):
        volumes = None
    try:
        # 사용 중이거나 다른 태그와 공유하는 이미지는 실제 삭제 단계에서 다시 확인한다.
        sources = guest_source_images(base, owner)
        require(all(re.fullmatch(IMAGE, tag, re.ASCII) for tag in sources), CONFLICT)
        images = guest_preview_names(guest_source_candidates(sources))
    except (Failure, OSError, ValueError, LookupError, TypeError, AttributeError):
        images = None

    preview = dict(name=name, generation=req["generation"], last_event=req["last_event"],
                   containers=len(containers), networks=len(networks), tags=len(tags), volumes=volumes, images=images)
    if current and current["domain"]:
        # 설정 본문과 다른 사이트 이름은 게스트에 두고 조회 시점의 동작만 보낸다.
        target, _, before, after = guest_proxy_removal(name, current)
        if target is None:
            preview["proxy"] = "absent"
        elif not after:
            preview["proxy"] = "remove"
        elif before == after:
            preview["proxy"] = "reapply"
        else:
            preview["proxy"] = "detach"
    require(guest_delete_files(base, req) == current and read(base / "owner.json") == owner, CONFLICT)
    return dict(delete_preview=preview)


def guest_delete_preview(req, base):
    guest_delete_path(base)
    # 기존 배포 잠금만 공유한다. 잠금이 없던 프로젝트는 조회 중 배포가 시작되면 결과를 버린다.
    path = ROOT / "deploy.lock"
    try:
        before = path.lstat()
    except FileNotFoundError:
        result = guest_delete_preview_data(req, base)
        require(not os.path.lexists(path), CONFLICT)
        return result
    require(stat.S_ISREG(before.st_mode) and before.st_uid == os.getuid(), CONFLICT)
    with os.fdopen(os.open(path, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK), "rb") as lock:
        require(os.path.samestat(before, os.fstat(lock.fileno())), CONFLICT)
        try:
            fcntl.flock(lock, fcntl.LOCK_SH | fcntl.LOCK_NB)
        except BlockingIOError:
            raise Failure("다른 배포가 진행 중입니다. 완료 후 다시 시도하세요.")
        result = guest_delete_preview_data(req, base)
        require(os.path.samestat(before, path.lstat()), CONFLICT)
        return result


def guest_delete(req, base):
    delete_volumes = req.get("delete_volumes", False)
    delete_images = req.get("delete_images", False)
    require(type(delete_volumes) is bool and type(delete_images) is bool, "삭제 옵션을 다시 확인하세요.")
    name = base.name
    current = guest_delete_files(base, req)
    owner = read(base / "owner.json")
    require(re.fullmatch("[0-9a-f]{32}", owner)
            and (not current or current.get("owner") == owner), CONFLICT)
    release = current["release"] if current else None
    containers, networks = guest_delete_resources(name, owner, release)
    tags = guest_delete_tags(name, base)
    volumes = guest_delete_volumes(base, owner, containers) if delete_volumes else {}
    sources = guest_source_images(base, owner) if delete_images else {}
    candidates = len(guest_source_candidates(sources))
    units = []
    if (base / "watch.py").exists():
        folder = Path.home() / ".config/systemd/user"
        for suffix in (".timer", ".service"):
            unit = folder / ("hsp-guest-deploy-" + name + suffix)
            require(not unit.is_symlink(), CONFLICT)
            if unit.exists():
                require(unit.is_file() and unit.read_bytes().startswith(b"# Home Server Preview managed\n"),
                        CONFLICT)
                units.append(unit)
    proxy = guest_proxy_removal(name, current) if current and current["domain"] else None
    log = []
    if units:
        timer(name, False, None, log)
    if proxy:
        guest_detach_proxy(name, current, proxy, log)
    # 실패 시 설정과 이력은 남겨 목록을 다시 조회한 뒤 남은 자원만 정리할 수 있다.
    if containers:
        run(["docker", "stop", *containers], "프로젝트 중지", timeout=150)
        run(["docker", "rm", *containers], "프로젝트 컨테이너 삭제", timeout=150)
    if networks:
        run(["docker", "network", "rm", *networks], "프로젝트 네트워크 삭제")
    require(guest_delete_resources(name, owner, release) == ([], []),
            "프로젝트 실행 자원이 남았습니다. 목록을 새로고침하세요.")
    for tag, expected in tags.items():
        # 컨테이너와 네트워크를 정리하는 사이에 같은 태그가 다른 이미지로 옮겨질 수 있다.
        current_id = run(["docker", "image", "inspect", tag, "--format", "{{.Id}}"], "배포 전용 태그 재확인")
        require(current_id == expected, "배포 이미지 태그가 변경됐습니다. Docker에서 확인하세요.")
        run(["docker", "image", "rm", "--no-prune", tag], "배포 전용 이미지 태그 삭제")
    for path in units:
        path.unlink()
    if units:
        run(["systemctl", "--user", "daemon-reload"], "자동 배포 설정 정리")
    guest_delete_files(base, req)
    require(read(base / "owner.json") == owner, CONFLICT)
    if delete_volumes:
        # 볼륨에는 불변 ID가 없어 컨테이너를 정리한 뒤 생성 시각과 연결 상태를 다시 대조한다.
        require(guest_delete_volumes(base, owner, []) == volumes,
                "볼륨 상태가 변경되었습니다. 다시 확인하세요.")
        for volume in volumes:
            run(["docker", "volume", "rm", volume], "프로젝트 데이터 볼륨 삭제", cleanup=("volume", volume))
    removed = guest_remove_sources(sources)
    shutil.rmtree(base)
    result = [name + " · 프로젝트를 삭제했습니다.",
              f"전용 볼륨 {len(volumes)}개 삭제" if delete_volumes else "데이터 볼륨 유지",
              f"로컬 원본 이미지 {removed}개 삭제" if delete_images else "원본 이미지 유지"]
    if removed < candidates:
        result.append(f"사용 중이거나 변경·미확인된 원본 {candidates - removed}개 제외")
    if candidates < len(sources):
        result.append(f"정리 대상이 아닌 원본 참조 {len(sources) - candidates}개")
    return dict(message=" · ".join(result), projects=projects())


def guest_proxy_blocks(data):
    # 마지막으로 수정한 프로젝트의 블록이 맨 앞에 온다. 순서만 무시하고
    # 사이트·포트의 짝과 전역 설정, 중복 및 추가 지시문은 그대로 비교한다.
    parts = data.split(b"\n}\n")
    return parts[:1], sorted(parts[1:-1]), parts[-1:]


def guest_proxy_snapshot():
    path = EDGE / "Caddyfile"
    require(not EDGE.is_symlink() and not path.is_symlink(), PROXY_CONFLICT)
    target, state = edge_container()
    require(target is None or (state and re.fullmatch("[0-9a-f]{64}", target)), PROXY_CONFLICT)
    data = None
    if path.exists():
        require(path.is_file() and path.stat().st_size <= 4194304, PROXY_CONFLICT)
        data = path.read_bytes()
    return target, state, data


def guest_publish_proxy(name, old_rules):
    before = guest_proxy_snapshot()
    target, state, data = before
    if old_rules:
        require(data and len(data) == len(old_rules)
                and guest_proxy_blocks(data) == guest_proxy_blocks(old_rules), PROXY_CONFLICT)
        # 다른 사이트까지 같이 시작하거나 중단할 수 있는 상태는 자동으로 복구하지 않는다.
        require(state == "running" or (not target and not routes(name, None)), PROXY_CONFLICT)
    else:
        require(not target, PROXY_CONFLICT)
    return before


def guest_apply_routes(change, data, log):
    target, state, previous = change["before"]
    require(guest_proxy_snapshot() == change["before"], PROXY_CONFLICT)
    if not data:
        if target:
            run(["docker", "rm", "-f", target], "전용 프록시 종료", log, cleanup=("proxy", target))
            change["after"] = (None, False, previous)
            require(guest_proxy_snapshot() == change["after"], PROXY_CONFLICT)
        return
    path = EDGE / "Caddyfile"
    if not target and previous is not None and data != previous:
        # 마지막 사이트를 제거하면 파일만 남는다. 소유자를 확인할 수 없는 원본은 따로 보존한다.
        backup = ROOT / ("Caddyfile.previous-" + secrets.token_hex(8))
        os.link(path, backup, follow_symlinks=False)
        log.append("미사용 프록시 설정 보관 · " + backup.name)
        require(guest_proxy_snapshot() == change["before"], PROXY_CONFLICT)
    if data != previous:
        write(path, data)
    change["after"] = (target, state, data)
    if state != "running":
        if target:
            run(["docker", "start", target], "Caddy 시작", log, cleanup=("proxy", target))
        else:
            target = start_proxy(log)
            require(re.fullmatch("[0-9a-f]{64}", target), PROXY_CONFLICT)
        change["after"] = (target, "running", data)
        run(caddy_ready(target), "Caddy 기동 확인", timeout=10, cleanup=("proxy", target))
    require(guest_proxy_snapshot() == change["after"], PROXY_CONFLICT)
    run(caddy_reload(target), "도메인 및 인증서 설정 반영", log, sensitive=True, cleanup=("proxy", target))
    require(guest_proxy_snapshot() == change["after"], PROXY_CONFLICT)


def guest_restore_routes(change, log):
    if "after" not in change:
        return
    target, _, previous = change["before"]
    applied = change["after"]
    actual = guest_proxy_snapshot()
    if target:
        require(actual == applied, PROXY_CONFLICT)
        guest_apply_routes({"before": applied}, previous, log)
        return
    # 방금 만든 컨테이너는 기동에 실패했을 수 있다. 최초 ID와 파일이 그대로인 경우에만 정리한다.
    if applied[0]:
        require(actual[0] == applied[0] and actual[2] == applied[2]
                and actual[1] in ("created", "running", "exited", "restarting", "dead"), PROXY_CONFLICT)
        guest_apply_routes({"before": actual}, b"", log)
    require(guest_proxy_snapshot() == (None, False, applied[2]), PROXY_CONFLICT)
    if previous is None:
        (EDGE / "Caddyfile").unlink()
    else:
        write(EDGE / "Caddyfile", previous)


def guest_proxy_config(name, current):
    require(isinstance(current["domain"], str) and len(current["domain"]) <= 253
            and re.fullmatch(DOMAIN, current["domain"]) and type(current["https"]) is bool
            and type(current["port"]) is int and 1024 <= current["port"] <= 65535,
            "저장된 도메인과 포트를 확인하세요.")
    path = EDGE / "Caddyfile"
    require(not EDGE.is_symlink() and not path.is_symlink(), PROXY_CONFLICT)
    wanted = routes(name, current)
    others = routes(name, None)
    proxy = edge_container()
    previous = None
    if path.exists():
        require(path.is_file() and path.stat().st_size in (len(wanted), len(others)), PROXY_CONFLICT)
        previous = path.read_bytes()
        if guest_proxy_blocks(previous) == guest_proxy_blocks(wanted):
            # 대상 블록만 제외해 나머지 사이트의 순서와 원본 바이트를 보존한다.
            if others:
                site = wanted.split(b"\n}\n", 2)[1] + b"\n}\n"
                others = previous.replace(site, b"", 1)
            wanted = previous
        else:
            require(others and guest_proxy_blocks(previous) == guest_proxy_blocks(others), PROXY_CONFLICT)
            others = previous
    return proxy, previous, wanted, others


def guest_proxy_removal(name, current):
    (target, state), previous, _, others = guest_proxy_config(name, current)
    require(not others or state == "running", PROXY_CONFLICT)
    require(target is None or (state and previous and re.fullmatch("[0-9a-f]{64}", target)), PROXY_CONFLICT)
    return target, state, previous, others


def guest_detach_proxy(name, current, plan, log):
    target, state, previous, others = plan
    require(guest_proxy_removal(name, current) == plan, PROXY_CONFLICT)
    if not state:
        # 마지막 사이트를 정리한 뒤 Docker 단계에서 실패했다면 프록시는 이미 없다.
        return
    cleanup = ("proxy", target)
    if not others:
        run(["docker", "rm", "-f", target], "전용 프록시 종료", log, cleanup=cleanup)
        return

    path = EDGE / "Caddyfile"
    if others != previous:
        write(path, others)
    # 앞선 재적용이 실패했을 수 있어 파일에 경로가 이미 없어도 실행 중인 프록시에 반영한다.
    try:
        run(caddy_reload(target), "도메인 및 인증서 설정 반영", log, sensitive=True, cleanup=cleanup)
    except Failure:
        if others != previous:
            # 실패한 사이 다른 사람이 수정한 파일이나 교체된 프록시를 되돌리지 않는다.
            require(guest_proxy_removal(name, current) == (target, state, others, others), PROXY_CONFLICT)
            write(path, previous)
            run(caddy_reload(target), "전용 프록시 설정 복원", log, sensitive=True, cleanup=cleanup)
        raise


def guest_redeploy_proxy(name, current):
    (target, state), previous, wanted, others = guest_proxy_config(name, current)
    if target is not None:
        require(re.fullmatch("[0-9a-f]{64}", target)
                and state in ("running", "exited", "created"), PROXY_CONFLICT)
    if state != "running":
        # 다른 프로젝트가 정지시킨 프록시까지 함께 시작하지 않는다.
        require(not others, PROXY_CONFLICT)
        for port in (80, 443):
            try:
                with socket.socket() as probe:
                    probe.bind(("0.0.0.0", port))
            except OSError:
                raise Failure("서버의 80·443 포트를 사용할 수 없습니다. 기존 프록시를 유지합니다.") from None
    return (target, state, previous), wanted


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
    restore = None
    try:
        # 일부만 처리된 경우에도 같은 확인이 다시 사용되지 않도록 실행 전에 세대를 변경한다.
        write(base / "current.json", dict(release=release, generation=rev, auto=current["auto"]))
        proxy = guest_redeploy_proxy(name, current) if action == "redeploy" and current["domain"] else None
        if action == "redeploy":
            activate(name, folder, log, force=True)
        else:
            run(compose(name, folder) + [action], "컨테이너 " + CONTROLS[action], log, 150)
        after = guest_status(guest_containers().get(name, []), current)
        require(after == ("stopped" if action == "stop" else "running"),
                "실행 상태를 확인하지 못했습니다. Docker 화면에서 확인하세요.")
        if proxy:
            # 컨테이너를 다시 만드는 사이에 프록시가 변경되면 기존 경로를 덮어쓰지 않는다.
            require(guest_redeploy_proxy(name, current) == proxy,
                    "재배포 중 프록시가 변경됐습니다. Caddy 설정을 확인하세요.")
            before, rules = proxy
            change = {"before": before}
            # 새 프록시 또는 실제로 바꾼 공유 경로만 복구한다. 기존 정지 프록시는 삭제하지 않는다.
            if not before[0] or (before[1] == "running" and rules != before[2]):
                restore = change
            guest_apply_routes(change, rules, log)
        event["status"] = "성공"
    except Exception as error:
        event["status"] = "실패"
        log.append(str(error) if isinstance(error, Failure) else "서버 실행 환경을 확인하세요.")
        if restore:
            try:
                guest_restore_routes(restore, log)
            except Exception:
                log.append("프록시 복구 실패 · Caddy를 확인하세요.")
    finally:
        write(base / rev / "log.json", redact(log, current["env"].values()))
        write(base / rev / "event.json", event)
    return dict(message=name + " · " + event["action"] + " " + event["status"],
                log=read(base / rev / "log.json"), projects=projects())
