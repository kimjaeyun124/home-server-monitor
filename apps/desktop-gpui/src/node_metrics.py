"""연결한 Proxmox 본체를 읽기만 한다. 노드와 게스트에 파일을 남기지 않는다."""
import json
import os
from pathlib import Path
import socket
import sys
import time


def read(path):
    try:
        return Path(path).read_text().strip()
    except (OSError, UnicodeError):
        return ""


def cpu_temperature():
    values = []
    for dev in Path("/sys/class/hwmon").glob("hwmon*"):
        if read(dev / "name") not in {"coretemp", "k10temp", "zenpower", "cpu_thermal"}:
            continue
        for sensor in dev.glob("temp*_input"):
            raw = read(sensor)
            if raw.isdigit() and 0 < int(raw) <= 130000:
                values.append(int(raw) / 1000)
    return max(values, default=None)


def physical_network():
    # 브리지, tap, veth까지 합치면 하나의 패킷이 여러 번 집계된다.
    counters = {}
    for dev in Path("/sys/class/net").iterdir():
        if (dev / "device").exists():
            pair = [read(dev / "statistics" / (axis + "_bytes")) for axis in ("rx", "tx")]
            if all(n.isdigit() for n in pair):
                counters[dev.name] = [int(n) for n in pair]
    return counters


def physical_disks():
    sizes = []
    for dev in Path("/sys/block").iterdir():
        if not (dev / "device").exists() or dev.name.startswith(("sr", "zram")):
            continue
        sectors = read(dev / "size")
        if sectors.isdigit() and int(sectors):
            sizes.append(int(sectors) * 512)
    return sizes


def filesystems():
    result = []
    devices = set()
    for line in read("/proc/self/mounts").splitlines():
        source, path, kind = line.split()[:3]
        if path != "/" and (not source.startswith("/dev/") or kind.startswith("fuse")):
            continue
        path = path.replace(r"\040", " ")
        try:
            device = os.stat(path).st_dev
            if device in devices:
                continue
            stats = os.statvfs(path)
            devices.add(device)
        except OSError:
            continue
        if stats.f_blocks:
            result.append(dict(name=path, total=stats.f_blocks * stats.f_frsize,
                               used=(stats.f_blocks - stats.f_bfree) * stats.f_frsize))
    return result


def storage(node):
    # pvestatd가 모은 현재 노드의 저장소만 사용한다. 원격 스토리지에 재접속하지 않는다.
    result = {}
    for line in read("/etc/pve/.rrd").splitlines():
        key, _, values = line.partition(":")
        parts = key.split("/")
        if len(parts) != 3 or parts[1] != node or not parts[0].startswith("pve-storage-"):
            continue
        fields = values.split(":")
        if len(fields) != 3 or not all(n.isdigit() for n in fields):
            continue
        timestamp, total, used = map(int, fields)
        if total and 0 <= time.time() - timestamp <= 60:
            result[parts[2]] = dict(name=parts[2], total=total, used=used)
    return [result[name] for name in sorted(result)]


def counters():
    # guest와 guest_nice는 이미 user와 nice에 포함된다.
    cpu = list(map(int, read("/proc/stat").splitlines()[0].split()[1:9]))
    return dict(at=time.monotonic(), ticks=sum(cpu), idle=cpu[3] + cpu[4],
                network=physical_network())


def main():
    node = socket.gethostname().split(".")[0]
    if not Path("/etc/pve/local").is_dir():
        raise SystemExit(79)
    initial = None
    if "initial" in sys.argv:
        initial = counters()
        time.sleep(0.3)
    memory = {k.rstrip(":"): int(v) * 1024 for k, v, *_ in
              (row.split() for row in read("/proc/meminfo").splitlines())}
    print(json.dumps(dict(node=node, uptime=int(float(read("/proc/uptime").split()[0])),
                          cores=os.cpu_count(), load=os.getloadavg(), temperature=cpu_temperature(),
                          ram=memory["MemTotal"], available=memory["MemAvailable"],
                          swap=memory["SwapTotal"], swap_free=memory["SwapFree"],
                          initial=initial, counters=counters(), disks=physical_disks(), filesystems=filesystems(),
                          stores=storage(node))))


if __name__ == "__main__":
    main()
