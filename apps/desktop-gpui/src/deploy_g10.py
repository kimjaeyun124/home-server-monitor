"""SSH 배포 작업. 게스트 전용 검사와 호스트 이름은 앱이 실행할 코드에만 결합한다."""
import datetime
import fcntl
import json
import os
from pathlib import Path
import re
import secrets
import shutil
import socket
import ssl
import subprocess
import sys
import tempfile

os.umask(0o077)
GUEST_HOST = globals().get("GUEST_HOST")
ROOT = Path.home() / ".local/share/home-server-preview" / ("guest-deploy" if GUEST_HOST else "deploy")
PROJECTS = ROOT / "projects"
EDGE = ROOT / "edge"
ROUTER = "hsp-guest-caddy" if GUEST_HOST else "hsp-managed-caddy"
NAME = r"[a-z][a-z0-9-]{0,35}"
KEY = r"[A-Za-z_][A-Za-z0-9_]{0,127}"
IMAGE = r"(?:[a-z0-9.-]+(?::[0-9]+)?/)?[a-z0-9][a-z0-9._/-]*(?::[\w.-]+)?(?:@sha256:[0-9a-f]{64})?"
DOMAIN = r"(?:[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?\.)+[a-z]{2,63}"
REV = r"\d{14}-[a-f0-9]{8}"


class Failure(Exception):
    pass


def require(ok, reason):
    if not ok:
        raise Failure(reason)


def write(path, data):
    path.parent.mkdir(mode=0o700, parents=True, exist_ok=True)
    with tempfile.NamedTemporaryFile(dir=path.parent, delete=False) as f:
        f.write(data if isinstance(data, bytes) else json.dumps(data, ensure_ascii=False).encode())
    os.replace(f.name, path)


def read(path):
    return json.loads(path.read_bytes())


def run(args, title, log=None, timeout=60, cwd=None, sensitive=False, model=None, cleanup=None):
    # Docker, Git의 진단 메시지에 포함된 명령 인자와 비밀 값을 그대로 내보내지 않는다.
    if log is not None:
        log.append("› " + title)
    payload = None
    if GUEST_HOST and VM_SUDO and args[0] == "docker":
        args, payload = guest_docker_command(args, model, cleanup)
    try:
        with tempfile.TemporaryFile() as output:
            proc = subprocess.run(args, cwd=cwd, stdin=subprocess.DEVNULL if payload is None else None,
                                  input=payload, stdout=output,
                                  stderr=output if log is not None and not sensitive else subprocess.DEVNULL,
                                  timeout=timeout, env={**os.environ, "GIT_TERMINAL_PROMPT": "0",
                                  "GIT_SSH_COMMAND": "ssh -o BatchMode=yes -o StrictHostKeyChecking=yes -o ForwardAgent=no",
                                  "BUILDKIT_PROGRESS": "plain", "COMPOSE_ANSI": "never"})
            length = output.tell()
            capture = log is not None and not sensitive
            output.seek(max(0, length - 16000) if capture else 0)
            data = output.read(16000 if capture else 4194305).decode(errors="replace")
            if capture:
                log.extend(line[:420] for line in data.splitlines()[-100:])
            require(proc.returncode == 0, title + " 실패")
            require(capture or length <= 4194304, title + " 응답이 너무 큽니다.")
            return data.strip()
    except FileNotFoundError:
        raise Failure(args[0] + " 설치를 확인하세요.")
    except subprocess.TimeoutExpired:
        raise Failure(title + " 시간 초과")


def github(repo):
    require(re.fullmatch(r"(?:https://github\.com/|git@github\.com:)[\w.-]+/[\w.-]+", repo, re.ASCII)
            and ".." not in repo, "GitHub 저장소 주소를 확인하세요.")
    return repo


def branches(repo, branch=None):
    args = ["git", "ls-remote", "--heads", github(repo)]
    if branch:
        args.append("refs/heads/" + branch)
    result = {}
    for line in run(args, "GitHub 브랜치 조회 · 저장소 주소와 서버 접근 권한 확인", timeout=30).splitlines():
        sha, ref = line.split("\t")
        if ref.startswith("refs/heads/") and re.fullmatch(r"[0-9a-f]{40,64}", sha):
            result[ref[11:]] = sha
    return result


def validate(spec):
    kind = spec["kind"]
    require(kind in ("image", "git", "compose", "yaml"), "배포 방식을 선택하세요.")
    if kind in ("git", "compose"):
        github(spec["source"])
        branch, file = spec["branch"], spec["file"]
        require(re.fullmatch(r"[\w][\w./-]{0,199}", branch) and ".." not in branch,
                "브랜치 이름을 확인하세요.")
        require(re.fullmatch(r"[\w.][\w./-]{0,240}", file) and ".." not in file.split("/"),
                "저장소 기준 파일 경로가 필요합니다.")
    elif kind == "image":
        require(re.fullmatch(IMAGE, spec["source"], re.ASCII), "이미지 이름과 태그를 확인하세요.")
    else:
        require(0 < len((spec.get("yaml") or "").encode()) <= 131072, "Compose YAML은 최대 128 KiB입니다.")
    require(not spec["auto"] or kind in ("git", "compose"), "자동 배포에는 브랜치가 필요합니다.")
    domain = spec["domain"]
    require(not domain or (len(domain) <= 253 and re.fullmatch(DOMAIN, domain)), "도메인을 확인하세요.")
    require(not spec["https"] or domain, "HTTPS에 사용할 도메인이 필요합니다.")
    port = spec["port"]
    require(port == 0 or 1024 <= port <= 65535, "게시 포트는 1024~65535입니다.")
    require(not domain or port, "도메인을 연결할 호스트 포트를 입력하세요.")
    if kind in ("image", "git"):
        require(1 <= spec["internal"] <= 65535, "컨테이너 포트를 확인하세요.")
    for key, value in spec["env"].items():
        require(not key.startswith(("DOCKER_", "COMPOSE_", "BUILDKIT_")), "Docker 제어 변수는 지정할 수 없습니다.")
        require(re.fullmatch(KEY, key) and isinstance(value, str) and not re.search(r"[\x00\r\n]", value),
                "환경 변수 이름과 값을 확인하세요.")


def active(directory):
    state = directory / "current.json"
    if not state.is_file():
        return None
    info = read(state)
    return read(directory / info["release"] / "spec.json") | info


def project_path(name):
    require(re.fullmatch(NAME, name), "프로젝트 이름은 영문 소문자로 시작하는 1~36자의 소문자·숫자·하이픈만 허용합니다.")
    return PROJECTS / name


def certificate(domain):
    try:
        with socket.create_connection(("127.0.0.1", 443), timeout=1) as conn:
            with ssl.create_default_context().wrap_socket(conn, server_hostname=domain) as tls:
                return "인증서 만료 " + tls.getpeercert()["notAfter"]
    except (OSError, KeyError):
        return "인증서 발급 대기 또는 연결 확인 필요"


def projects():
    entries = []
    if GUEST_HOST:
        run(["docker", "compose", "version"], "게스트 Docker Compose 설치 확인")
        groups = guest_containers()
    for directory in sorted(PROJECTS.glob("*")):
        if not directory.is_dir() or not re.fullmatch(NAME, directory.name):
            continue
        config = active(directory)
        # 같은 초에 시작한 작업의 ID 뒷부분은 무작위다. 완료 기록이 교체된 순서로 표시한다.
        events = sorted(directory.glob("*/event.json"), key=lambda p: p.stat().st_mtime_ns,
                        reverse=True)
        history = [read(p) for p in events[:20]]
        if not config and not history:
            continue
        runtime = guest_status(groups.get(directory.name, []), config) if GUEST_HOST else None
        if config:
            # 앱에는 키 목록만 반환한다. 저장된 환경 변수 또는 Compose 원문은 반환하지 않는다.
            config = {k: config[k] for k in ("kind", "source", "branch", "file", "internal", "port",
                      "domain", "https", "auto", "release", "generation", "commit") if k in config} | {
                "env": dict.fromkeys(config["env"])}
            if config["https"]:
                config["certificate"] = certificate(config["domain"])
        entries.append(dict(name=directory.name, config=config, history=history, runtime=runtime))
    return entries


def image_status(image, digests):
    require(re.fullmatch(IMAGE, image, re.ASCII) and not image.startswith("sha256:"),
            "레지스트리 이미지 이름이 필요합니다.")
    require(digests, "로컬 빌드 이미지에는 비교할 레지스트리 다이제스트가 없습니다.")
    result = run(["docker", "buildx", "imagetools", "inspect", image],
                 "레지스트리 조회 · Docker Buildx 설치 및 로그인 확인", timeout=40)
    digest = re.search(r"^Digest:\s+(sha256:[a-f0-9]{64})", result, re.MULTILINE)
    require(digest, "이미지 다이제스트를 확인할 수 없습니다.")
    latest = digest[1]
    current = any(d.endswith("@" + latest) for d in digests)
    return ("현재 버전" if current else "새 버전 있음") + " · " + image + " · " + latest[:19]


def check_container(req):
    cid = req["id"]
    require(re.fullmatch("[0-9a-f]{64}", cid), "컨테이너를 다시 선택하세요.")
    data = run(["docker", "inspect", "--type", "container", "--format",
                "{{json .Config.Image}} {{.Image}}", cid], "컨테이너 확인")
    original, iid = data.rsplit(" ", 1)
    require(json.loads(original) == req["image"], "이미지가 바뀌었습니다. 다시 선택하세요.")
    digests = json.loads(run(["docker", "image", "inspect", "--format", "{{json .RepoDigests}}", iid],
                             "로컬 이미지 확인"))
    return image_status(req["image"], digests)


def compose(name, folder):
    return ["docker", "compose", "-p", "hsp-" + name, "--project-directory", str(folder / "src"),
            "--env-file", str(folder / "vars.env"), "-f", str(folder / "frozen.json")]


def prepare(name, spec, folder, log, tagged):
    src = folder / "src"
    kind = spec["kind"]
    if kind in ("git", "compose"):
        sha = branches(spec["source"], spec["branch"]).get(spec["branch"])
        require(sha, "선택한 브랜치를 찾을 수 없습니다.")
        run(["git", "clone", "--depth=1", "--single-branch", "--branch", spec["branch"],
             "--", spec["source"], str(src)], "GitHub 소스 다운로드", log, 180, sensitive=True)
        require(run(["git", "-C", str(src), "rev-parse", "HEAD"], "커밋 확인") == sha,
                "빌드 전 브랜치가 바뀌었습니다. 다시 배포하세요.")
        spec["commit"] = sha
        file = (src / spec["file"]).resolve()
        require(not src.is_symlink() and file.is_relative_to(src.resolve()) and file.is_file(),
                "지정한 파일을 저장소에서 찾을 수 없습니다.")
    else:
        src.mkdir()
    env_path = folder / "vars.env"
    variables = "".join(k + "=" + json.dumps(v.replace("$", "$$"), ensure_ascii=False) + "\n"
                        for k, v in spec["env"].items())
    write(env_path, variables.encode() if kind in ("yaml","compose") else b"")
    if kind in ("yaml", "compose"):
        if kind == "yaml":
            file = src / "compose.yaml"
            write(file, spec["yaml"].encode())
        # 원본 .env 자동 로드와 셸 환경의 우선순위를 분리한다.
        model = json.loads(run(["docker", "compose", "-p", "hsp-" + name,
            "--env-file", str(env_path), "-f", str(file), "config", "--format", "json"]
            + (["--no-env-resolution"] if GUEST_HOST else []),
            "Compose 구성 확인", log, sensitive=True))
    else:
        app = {"environment": spec["env"], "restart": "unless-stopped"}
        if spec["port"]:
            app["ports"] = [f"127.0.0.1:{spec['port']}:{spec['internal']}"]
        if kind == "git":
            app["build"] = {"context": str(src), "dockerfile": str(file)}
        else:
            app["image"] = spec["source"]
        model = {"services": {"app": app}}

    services = model["services"]
    require(services and len(services) <= 24, "서비스는 프로젝트당 1~24개까지 가능합니다.")
    require(not model.get("secrets") and not model.get("configs"),
            "호스트의 secrets 및 configs 파일을 사용하는 Compose는 지원하지 않습니다.")
    if GUEST_HOST:
        guest_model(model, spec, folder.name)
    if kind in ("compose", "yaml") and spec["domain"]:
        require(any(str(p.get("published")) == str(spec["port"]) and p.get("host_ip") == "127.0.0.1"
                    and p.get("protocol", "tcp") == "tcp"
                    for svc in services.values() for p in svc.get("ports", [])),
                "도메인 연결에는 Compose의 127.0.0.1 게시 포트가 필요합니다.")
    spec["images"] = {}
    build = False
    for index, (service, item) in enumerate(services.items()):
        require(not any(item.get(k) for k in ("privileged", "devices", "cap_add", "container_name",
                "network_mode", "pid", "ipc", "volumes_from", "post_start", "pre_stop", "profiles",
                "use_api_socket", "develop", "runtime", "provider")),
                "특권, 호스트 공유, 고정 컨테이너 이름 또는 프로필은 지원하지 않습니다.")
        require(all(v.get("type") != "bind" for v in item.get("volumes", [])),
                "호스트 경로 대신 이름 있는 볼륨을 사용하세요.")
        tag = f"hsp-{name}-s{index}:{folder.name}"
        if item.get("build"):
            cfg = item["build"]
            context = Path(cfg["context"]).resolve()
            require(context.is_relative_to(src.resolve()) and
                    (context / cfg.get("dockerfile", "Dockerfile")).resolve().is_relative_to(src.resolve())
                    and not any(cfg.get(k) for k in ("additional_contexts", "ssh", "entitlements", "secrets")),
                    "빌드 경로는 저장소 내부만 지원합니다.")
            build = True
        else:
            image = item.get("image", "")
            require(re.fullmatch(IMAGE, image, re.ASCII), "서비스별 이미지 이름이 필요합니다.")
            run(["docker", "pull", image], "이미지 가져오기 · " + service, log, 300)
            detail = json.loads(run(["docker", "image", "inspect", image, "--format",
                '{"id":{{json .Id}},"refs":{{json .RepoDigests}}}'], "이미지 버전 확인"))
            if GUEST_HOST:
                require(re.fullmatch(r"sha256:[0-9a-f]{64}", detail["id"]), "이미지 ID를 확인할 수 없습니다.")
            run(["docker", "tag", detail["id"], tag], "배포 버전 고정")
            if GUEST_HOST:
                tagged[index] = detail["id"]
            spec["images"][service] = dict(image=image, digests=detail["refs"] or [])
        item["image"] = tag
        item["pull_policy"] = "never"
    for section in ("networks", "volumes"):
        for key, data in (model.get(section) or {}).items():
            require(not data.get("external") and not data.get("driver_opts")
                    and data.get("name", "hsp-" + name + "_" + key) == "hsp-" + name + "_" + key,
                    "기존 외부 네트워크·볼륨은 연결할 수 없습니다.")
    frozen = folder / "frozen.json"

    def save_model():
        data = json.dumps(model)
        # Compose config가 다시 읽을 수 있게 이스케이프한 값은 중복 변환하지 않는다.
        if not GUEST_HOST or kind not in ("yaml", "compose"):
            data = data.replace("$", "$$")
        encoded = data.encode()
        write(frozen, encoded)
        return encoded

    frozen_data = save_model()
    if build:
        run(compose(name, folder) + ["build", "--pull"], "Docker 이미지 빌드", log, 900,
            sensitive=bool(GUEST_HOST) and kind in ("yaml", "compose"), model=frozen_data)
    ids = {}
    for svc, item in services.items():
        ids[svc] = run(["docker", "image", "inspect", item["image"], "--format", "{{.Id}}"], "빌드 결과 확인")
        item.pop("build", None)
    save_model()
    write(folder / "ids.json", ids)
    write(folder / "spec.json", spec)


def routes(name, config):
    rules = []
    seen = set()
    for item in [config] + [active(p) for p in sorted(PROJECTS.glob("*")) if p.name != name]:
        if not item or not item.get("domain"):
            continue
        host = item["domain"]
        require(host not in seen, "이미 다른 프로젝트가 사용 중인 도메인입니다.")
        seen.add(host)
        site = ("https://" if item["https"] else "http://") + host
        rules.append(f"{site} " + "{\n\treverse_proxy 127.0.0.1:" + str(item["port"]) + "\n}")
    if not rules:
        return b""
    return ("{\n\tadmin unix//tmp/hsp-caddy.sock\n}\n" + "\n".join(rules) + "\n").encode()


def edge_container():
    marker = run(["docker", "ps", "-a", "--no-trunc", "--filter", "name=^/" + ROUTER + "$",
                  "--format", '{{.ID}}|{{.Label "io.hsp.router"}}|{{.State}}'], "도메인 프록시 확인")
    if not marker:
        return None, False
    parts = marker.split("|")
    require(len(parts) == 3 and parts[1] == "managed-v1" and (EDGE / "Caddyfile").is_file(),
            "같은 이름의 외부 프록시가 있습니다. 기존 프록시를 유지합니다.")
    return parts[0], parts[2]


def edge_running():
    return edge_container()[1]


def caddy_reload(target):
    return ["docker", "exec", target, "caddy", "reload", "--config", "/etc/caddy/Caddyfile",
            "--address", "unix//tmp/hsp-caddy.sock"]


def start_proxy(log):
    volume = "hsp-guest-caddy" if GUEST_HOST else "hsp-caddy"
    return run(["docker", "run", "--name", ROUTER, "--label", "io.hsp.router=managed-v1",
                "--network", "host", "--restart", "unless-stopped", "-d",
                "-v", str(EDGE) + ":/etc/caddy:ro", "-v", volume + "-data:/data",
                "-v", volume + "-config:/config", "caddy:2-alpine"],
               "Caddy 프록시 시작", log, 150, sensitive=bool(GUEST_HOST))


def caddy_ready(target):
    return ["docker", "exec", target, "sh", "-c",
            "for i in 1 2 3 4 5; do test -S /tmp/hsp-caddy.sock && exit 0; sleep 1; done; exit 1"]


def apply_routes(data, log):
    state = edge_running()
    if not data:
        if state:
            run(["docker", "rm", "-f", ROUTER], "전용 프록시 종료", log)
        return
    write(EDGE / "Caddyfile", data)
    if not state:
        start_proxy(log)
    elif state != "running":
        run(["docker", "start", ROUTER], "Caddy 시작", log)
    # 새 컨테이너의 관리자 소켓이 만들어질 때까지 짧게 기다린다.
    run(caddy_ready(ROUTER), "Caddy 기동 확인", timeout=10)
    run(caddy_reload(ROUTER), "도메인 및 인증서 설정 반영", log, sensitive=True)


def timer(name, enable, engine, log):
    unit = ("hsp-guest-deploy-" if GUEST_HOST else "hsp-deploy-") + name
    units = Path.home() / ".config/systemd/user"
    timer_path = units / (unit + ".timer")
    service = units / (unit + ".service")
    ctl = ["systemctl", "--user"]
    marker = b"# Home Server Preview managed\n"
    for path in (timer_path, service):
        require(not path.exists() or path.read_bytes().startswith(marker), "기존 systemd 유닛 이름이 겹칩니다.")
    if not enable:
        if timer_path.exists():
            run(ctl + ["disable", "--now", unit + ".timer"], "자동 배포 중지", log)
        return
    require(engine, "자동 배포 프로그램을 확인하세요.")
    write(project_path(name) / "watch.py", engine.encode())
    write(service, marker + (
        "[Unit]\nDescription=Home Server branch watcher\n[Service]\nType=oneshot\n"
        "UMask=0077\nTimeoutStartSec=1800\n"
        "ExecStart=/usr/bin/python3 -I %h/.local/share/home-server-preview/" + ROOT.name + "/projects/"
        + name + "/watch.py --tick " + name + "\n").encode())
    write(timer_path, marker + (
        "[Unit]\nDescription=Home Server branch poll\n[Timer]\n"
        "OnActiveSec=90s\nOnUnitInactiveSec=90s\nAccuracySec=10s\n[Install]\n"
        "WantedBy=timers.target\n").encode())
    run(ctl + ["daemon-reload"], "사용자 systemd 설정 로드", log)
    run(ctl + ["enable", "--now", unit + ".timer"], "브랜치 자동 배포 시작", log)


def activate(name, folder, log, force=False):
    ids = read(folder / "ids.json")
    model = (folder / "frozen.json").read_bytes()
    for key, service in json.loads(model)["services"].items():
        actual = run(["docker", "image", "inspect", service["image"], "--format", "{{.Id}}"],
                     "저장된 이미지 확인")
        require(actual == ids[key], "저장된 이미지가 변경되어 적용을 중단했습니다.")
    args = ["up", "-d", "--no-build", "--pull", "never", "--remove-orphans",
            "--wait", "--wait-timeout", "75"]
    if force:
        args.append("--force-recreate")
    run(compose(name, folder) + args, "컨테이너 교체 및 상태 확인", log, 150, model=model)


def utc():
    return datetime.datetime.now(datetime.timezone.utc)


def redact(lines, values):
    out = "\n".join(lines)
    for v in sorted(set(values), key=len, reverse=True):
        if v:
            out = out.replace(v, "***")
    out = re.sub(r"(?im)^.*(?:password|secret|token|authorization|private.key|api.key).*$", "[보호된 로그]", out)
    return re.sub(r"[\x00-\x09\x0b-\x1f\x7f]", "", out)[-32000:]


def publish(req, prev, engine):
    name = req["name"]
    base = project_path(name)
    old = prev and base / prev["release"]
    action = req["op"]
    rollback = action == "rollback"
    now = utc()
    rev = now.strftime("%Y%m%d%H%M%S-") + secrets.token_hex(4)
    folder = base / rev
    target = folder
    if rollback:
        dest = req["target"]
        require(re.fullmatch(REV, dest), "잘못된 복원 대상입니다.")
        target = base / dest
        saved = read(target / "event.json")
        require(prev and dest != prev["release"] and saved["status"] == "성공"
                and saved["release"] == dest, "이전의 성공한 배포 버전만 복원할 수 있습니다.")
        spec = read(target / "spec.json") | {"auto": False}
    elif action in ("update", "tick"):
        require(prev, "배포된 프로젝트가 없습니다.")
        spec = read(old / "spec.json") | {"auto": prev["auto"]}
    else:
        spec = req["spec"]
        if prev:
            spec["env"] = {k: prev["env"].get(k) if v is None else v for k, v in spec["env"].items()}
            if spec["kind"] == "yaml" and spec.get("yaml") is None:
                spec["yaml"] = prev.get("yaml")
    validate(spec)
    if GUEST_HOST and action != "tick" and (spec["auto"] or (prev and prev["auto"])):
        guest_timer_check()
    if not old:
        existing = run(["docker", "ps", "-aq", "--filter", "label=com.docker.compose.project=hsp-" + name],
                       "기존 프로젝트 확인")
        require(not existing, "기존 Docker 프로젝트와 이름이 겹칩니다.")
    if GUEST_HOST:
        owner = guest_owner(base, prev)
        if rollback:
            require(spec.get("owner") == owner, CONFLICT)
        spec["owner"] = owner
        versions = {old.name} if old else set()
        previous_status = guest_status(guest_guard(name, owner, versions), prev)
    rule_change = (spec["domain"] or (prev and prev["domain"])) and (
        not prev or any(spec[k] != prev[k] for k in ("domain", "https", "port")))
    proxy_change = None
    if rule_change:
        new_rules, old_rules = routes(name, spec), routes(name, prev)
        if GUEST_HOST:
            proxy_change = {"before": guest_publish_proxy(name, old_rules)}
        if new_rules and not (proxy_change["before"][1] if GUEST_HOST else edge_running()):
            for port in (80, 443):
                try:
                    with socket.socket() as probe:
                        probe.bind(("0.0.0.0", port))
                except OSError:
                    raise Failure("서버의 80·443 포트를 사용할 수 없습니다. 기존 프록시를 유지합니다.")
    event = dict(id=rev, release=target.name, time=now.strftime("%Y-%m-%d %H:%M UTC"),
                 action={"rollback": "롤백", "tick": "자동 배포", "update": "업데이트"}.get(action, "배포"),
                 status="진행 중", version=spec["source"] or "Compose")
    log = [event["time"] + "  " + name + "  " + event["action"]]
    write(folder / "event.json", event)
    swapped = routed = scheduled = False
    tagged = {}
    try:
        if not rollback:
            prepare(name, spec, folder, log, tagged)
        if spec.get("commit"):
            event["version"] = spec["branch"] + " · " + spec["commit"][:12]
        elif spec.get("images"):
            ref = next(iter(spec["images"].values()))
            event["version"] = ref["image"] + " · " + next(iter(read(target / "ids.json").values()))[7:19]
        if GUEST_HOST:
            guest_guard(name, owner, versions)
            if proxy_change:
                require(guest_proxy_snapshot() == proxy_change["before"], PROXY_CONFLICT)
        swapped = True
        activate(name, target, log)
        if GUEST_HOST:
            require(guest_guard(name, owner, {target.name}), "배포한 컨테이너를 확인할 수 없습니다.")
        if rule_change:
            routed = True
            if proxy_change:
                guest_apply_routes(proxy_change, new_rules, log)
            else:
                apply_routes(new_rules, log)
        if action != "tick" and (spec["auto"] or (prev and prev["auto"])):
            scheduled = True
            timer(name, spec["auto"], engine, log)
        if proxy_change and scheduled:
            require(guest_proxy_snapshot() == proxy_change.get("after", proxy_change["before"]), PROXY_CONFLICT)
        write(base / "current.json", dict(release=target.name, generation=rev, auto=spec["auto"]))
        event["status"] = "성공"
        log.append("완료 · " + event["version"])
    except Exception as error:
        event["status"] = "실패"
        log.append(str(error) if isinstance(error, Failure) else "프로젝트 구성 또는 서버 실행 환경을 확인하세요.")
        if swapped:
            try:
                if GUEST_HOST:
                    guest_guard(name, owner, versions | {target.name})
                if old:
                    activate(name, old, log)
                    if GUEST_HOST and previous_status == "stopped":
                        run(compose(name, old) + ["stop"], "이전 정지 상태 복구", log, 150)
                else:
                    run(compose(name, folder) + ["down"], "첫 배포 정리", log, 120)
            except Exception:
                log.append("컨테이너 복구 실패 · 서버에서 상태를 확인하세요.")
            if routed:
                try:
                    if proxy_change:
                        guest_restore_routes(proxy_change, log)
                    else:
                        apply_routes(old_rules, log)
                except Exception:
                    log.append("프록시 복구 실패 · Caddy를 확인하세요.")
            if scheduled:
                try:
                    timer(name, bool(prev and prev["auto"]), engine, log)
                except Exception:
                    log.append("자동 배포 설정 복구 실패 · 사용자 타이머를 확인하세요.")
        if not rollback:
            # 실패한 빌드의 원본 및 비밀 설정은 보관하지 않는다.
            shutil.rmtree(folder / "src", ignore_errors=True)
            for file in ("vars.env", "frozen.json", "spec.json"):
                (folder / file).unlink(missing_ok=True)
            if tagged and not (folder / "ids.json").exists():
                # 첫 준비 도중 실패해도 고정이 끝난 전용 태그만 다음 정리 대상에 넣는다.
                # 앞 서비스가 빌드 대상이면 빈 자리를 두어 sN 번호가 당겨지지 않게 한다.
                write(folder / "ids.json", {f"s{i}": tagged.get(i) for i in range(max(tagged) + 1)})
    finally:
        write(folder / "log.json", redact(log, list(spec["env"].values())))
        write(folder / "event.json", event)
    return dict(message=name + " · " + event["action"] + " " + event["status"],
                log=read(folder / "log.json"), projects=projects())


def check(prev):
    statuses = []
    if prev["kind"] in ("git", "compose"):
        latest = branches(prev["source"], prev["branch"]).get(prev["branch"])
        require(latest, "원격 브랜치를 찾을 수 없습니다.")
        statuses.append(("현재 커밋" if latest == prev["commit"] else "새 커밋 있음") + " · " + latest[:12])
    for image in prev.get("images", {}).values():
        try:
            statuses.append(image_status(image["image"], image["digests"]))
        except Failure as error:
            statuses.append(image["image"] + " · " + str(error))
    return "\n".join(statuses)


def handle(req):
    action = req["op"]
    if action == "list":
        return dict(projects=projects())
    if action == "branches":
        names = sorted(branches(req["source"]))
        require(names, "브랜치가 없습니다.")
        return dict(branches=names[:1000])
    if action == "inspect":
        return dict(message=check_container(req))
    if action == "deletepreview":
        require(GUEST_HOST, "알 수 없는 작업입니다.")
        require(set(req) == {"op", "name", "generation", "last_event"}
                and all(isinstance(value, str) for value in req.values()), "삭제 대상 정보를 다시 확인하세요.")
        return guest_delete_preview(req, project_path(req["name"]))
    name = req["name"]
    base = project_path(name)
    if action == "log":
        require(re.fullmatch(REV, req["target"]), "로그 대상을 다시 선택하세요.")
        path = base / req["target"] / "log.json"
        require(path.exists(), "배포가 완료되면 로그를 볼 수 있습니다.")
        result = dict(log=read(path))
        # 완료 기록은 로그보다 늦게 교체된다. 결과가 불완전해도 보호된 로그는 반환한다.
        try:
            event = read(path.parent / "event.json")
        except (OSError, ValueError, RecursionError):
            return result
        if (isinstance(event, dict) and event.get("id") == req["target"]
                and event.get("status") in ("성공", "실패")):
            result["log_event"] = dict(id=event["id"], status=event["status"])
        return result
    if action == "check":
        info = active(base)
        require(info, "먼저 프로젝트를 배포하세요.")
        return dict(message=check(info))
    require(action in ("publish", "update", "rollback", "tick", "pause")
            or (GUEST_HOST and (action == "delete" or action in CONTROLS)), "알 수 없는 작업입니다.")
    if action == "delete":
        require(base.is_dir(), "삭제할 프로젝트가 없습니다. 목록을 새로고침하세요.")
        guest_delete_path(base)
    ROOT.mkdir(parents=True, mode=0o700, exist_ok=True)
    with (ROOT / "deploy.lock").open("a") as lock:
        try:
            fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError:
            raise Failure("다른 배포가 진행 중입니다. 완료 후 다시 시도하세요.")
        if action == "delete":
            return guest_delete(req, base)
        current = active(base)
        if action == "tick":
            if not current or not current["auto"]:
                return {}
            latest = branches(current["source"], current["branch"]).get(current["branch"])
            if not latest or latest == current["commit"]:
                return {}
            # 같은 커밋의 실패를 매 주기마다 반복하지 않는다.
            attempt = base / "last-attempt.json"
            if attempt.exists() and read(attempt) == [current["generation"], latest]:
                return {}
            if GUEST_HOST and VM_SUDO is not None:
                vm_deploy_check()
            write(attempt, [current["generation"], latest])
        else:
            require(req["generation"] == (current["generation"] if current else ""),
                    "배포 상태가 바뀌었습니다. 프로젝트를 새로고침하세요.")
        if GUEST_HOST and action in CONTROLS:
            return guest_control(name, current, action)
        if action == "pause":
            require(current and current["auto"], "자동 배포가 꺼져 있습니다.")
            timer(name, False, None, [])
            write(base / "current.json", dict(release=current["release"], auto=False,
                                               generation=secrets.token_hex(16)))
            return dict(message="자동 배포를 중지했습니다.", projects=projects())
        return publish(req, current, req.get("engine"))


if __name__ == "__main__":
    try:
        if GUEST_HOST:
            guest_start()
        else:
            require(socket.gethostname() == "g10-server", "G10 호스트 이름이 일치하지 않습니다.")
            if len(sys.argv) == 3 and sys.argv[1] == "--tick":
                handle(dict(op="tick", name=sys.argv[2]))
            else:
                print(json.dumps(handle(json.load(sys.stdin)), ensure_ascii=False))
    except Failure as e:
        print(json.dumps({"error": str(e)}))
        if len(sys.argv) > 1:
            sys.exit(1)
    except Exception:
        print(json.dumps({"error": "서버의 배포 설정, 파일 권한, Docker Compose 버전을 확인하세요."}))
        if len(sys.argv) > 1:
            sys.exit(1)
