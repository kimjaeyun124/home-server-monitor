"""G10에서 SSH 요청 한 건을 처리한다. 서버에 스크립트나 설정을 설치하지 않는다."""
import ctypes
import errno
import json
import os
import secrets
import signal
import stat
import sys

os.umask(0o077)
DIRECTORY = os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW
STALE = "폴더 또는 파일이 변경되었습니다. 목록을 다시 열어주세요."


class Failure(Exception):
    pass


def require(condition, message):
    if not condition:
        raise Failure(message)


def valid(name):
    return (isinstance(name, str) and name not in ("", ".", "..") and "/" not in name
            and name.isprintable() and len(os.fsencode(name)) <= 255)


def identity(s):
    return f"{s.st_dev}:{s.st_ino}"


def version(s):
    return f"{identity(s)}:{s.st_ctime_ns}"


def directory(fd, parts):
    # 각 단계의 디렉터리 핸들을 고정한다. 문자열 접두사 비교나 심볼릭 링크에 의존하지 않는다.
    for part in parts:
        require(valid(part), "폴더 경로에 사용할 수 없는 이름이 있습니다.")
        child = os.open(part, DIRECTORY, dir_fd=fd)
        os.close(fd)
        fd = child
    return fd


def root_path(path):
    require(path.startswith("/") or path == "~" or path.startswith("~/"),
            "절대 경로나 ~/로 시작하는 기존 폴더를 지정하세요.")
    path = os.path.expanduser(path)
    require(path.startswith("/"), "G10의 홈 폴더를 찾을 수 없습니다.")
    return "/" + "/".join(p for p in path.split("/") if p)


def kind(mode):
    if stat.S_ISDIR(mode):
        return "folder"
    if stat.S_ISREG(mode):
        return "file"
    if stat.S_ISLNK(mode):
        return "link"
    return "other"


def listing(fd, folder):
    entries = []
    skipped = 0
    with os.scandir(fd) as items:
        for item in items:
            if not valid(item.name) or item.name.startswith(".hsm-upload-"):
                skipped += 1
                continue
            try:
                s = item.stat(follow_symlinks=False)
            except FileNotFoundError:
                continue
            entries.append(dict(name=item.name, kind=kind(s.st_mode), size=s.st_size,
                                modified=int(s.st_mtime), version=version(s)))
            require(len(entries) <= 20000, "항목이 너무 많습니다. 하위 폴더 경로를 직접 열어주세요.")
    entries.sort(key=lambda e: (e["kind"] != "folder", e["name"].casefold()))
    return dict(folder=folder, entries=entries, skipped=skipped)


def rename_new(src, old, dst, new):
    # 검사 이후 대상이 새로 생겨도 덮어쓰지 않는다. 지원되지 않는 파일시스템에서는 중단한다.
    rename = getattr(ctypes.CDLL(None, use_errno=True), "renameat2", None)
    require(rename is not None, "이 서버는 덮어쓰기 방지 이동을 지원하지 않습니다.")
    if rename(src, os.fsencode(old), dst, os.fsencode(new), 1) != 0:  # RENAME_NOREPLACE
        raise OSError(ctypes.get_errno(), "renameat2")


def upload(fd, name, size):
    require(type(size) is int and size >= 0, "파일 크기를 확인할 수 없습니다.")
    try:
        os.stat(name, dir_fd=fd, follow_symlinks=False)
    except FileNotFoundError:
        pass
    else:
        raise FileExistsError()
    temp = ".hsm-upload-" + secrets.token_hex(16)
    raw = os.open(temp, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600, dir_fd=fd)
    original = os.fstat(raw)
    try:
        with os.fdopen(raw, "wb") as output:
            print("READY", flush=True)
            while size:
                chunk = sys.stdin.buffer.read(min(size, 256 * 1024))
                require(chunk, "전송이 중단되었습니다.")
                output.write(chunk)
                size -= len(chunk)
            # Mac에서 원본 파일과 연결 대상을 마지막으로 확인한 뒤 보내는 완료 표시.
            require(sys.stdin.buffer.read(1) == b"\x01", "업로드가 완료되지 않았습니다.")
            output.flush()
            os.fsync(output.fileno())
        require(os.path.samestat(original, os.stat(temp, dir_fd=fd, follow_symlinks=False)), STALE)
        rename_new(fd, temp, fd, name)
    finally:
        try:
            if os.path.samestat(original, os.stat(temp, dir_fd=fd, follow_symlinks=False)):
                os.unlink(temp, dir_fd=fd)
        except FileNotFoundError:
            pass


def run(req):
    op = req["op"]
    origin = req.get("folder")
    root = root_path(req["root"] if op == "open" else origin["root"])
    base = directory(os.open("/", DIRECTORY), [p for p in root.split("/") if p])
    base_id = identity(os.fstat(base))
    if origin is not None:
        require(base_id == origin["root_id"], STALE)
    path = [] if origin is None else origin["path"]
    if op == "browse":
        path = req["path"]
    fd = directory(os.dup(base), path)
    folder = dict(root=root, root_id=base_id, path=path, id=identity(os.fstat(fd)))
    if op in ("open", "browse"):
        return listing(fd, folder)
    require(folder == origin, STALE)
    name = req["name"]
    require(valid(name) and not name.startswith(".hsm-upload-"), "사용할 수 없는 이름입니다.")
    if op == "mkdir":
        os.mkdir(name, 0o700, dir_fd=fd)
    elif op == "upload":
        upload(fd, name, req["size"])
    elif op == "move":
        source = req["source"]
        require(source["root"] == root and source["root_id"] == base_id, STALE)
        src = directory(os.dup(base), source["path"])
        require(identity(os.fstat(src)) == source["id"], STALE)
        old = req["item"]["name"]
        require(valid(old), "원본 이름을 확인하세요.")
        s = os.stat(old, dir_fd=src, follow_symlinks=False)
        require(version(s) == req["item"]["version"] and kind(s.st_mode) in ("folder", "file"), STALE)
        require(not stat.S_ISDIR(s.st_mode) or path[:len(source["path"]) + 1] != source["path"] + [old],
                "폴더를 자기 자신이나 하위 폴더로 이동할 수 없습니다.")
        rename_new(src, old, fd, name)
    else:
        raise Failure("지원하지 않는 작업입니다.")


def stop(*_):
    raise TimeoutError()


signal.signal(signal.SIGTERM, stop)
try:
    request = json.loads(sys.stdin.buffer.readline(128 * 1024))
    reply = {"ok": True, "listing": run(request)}
except Failure as exc:
    reply = {"error": str(exc)}
except FileExistsError:
    reply = {"error": "같은 이름의 항목이 있습니다. 덮어쓰지 않았습니다."}
except FileNotFoundError:
    reply = {"error": "파일이나 폴더를 찾지 못했습니다. 경로를 확인하세요."}
except PermissionError:
    reply = {"error": "G10 SSH 계정에 이 작업을 수행할 권한이 없습니다."}
except OSError as exc:
    reply = {"error": {
        errno.ENOSPC: "저장 공간이 부족합니다.",
        errno.EDQUOT: "저장 공간 할당량을 초과했습니다.",
        errno.EROFS: "읽기 전용 저장 공간입니다.",
        errno.EXDEV: "서로 다른 파일시스템 사이에서는 이동할 수 없습니다.",
        errno.ELOOP: "심볼릭 링크를 따라갈 수 없습니다.",
        errno.ENOTDIR: "실제 폴더 경로를 지정하세요. 심볼릭 링크는 열 수 없습니다.",
        errno.EINVAL: "이 경로나 파일시스템에서는 안전하게 이동할 수 없습니다.",
    }.get(exc.errno, "G10 파일 작업을 완료하지 못했습니다. 목록을 새로고침하세요.")}
except (KeyError, ValueError, TypeError):
    reply = {"error": "파일 작업 요청 형식이 올바르지 않습니다."}
print(json.dumps(reply, ensure_ascii=False), flush=True)
