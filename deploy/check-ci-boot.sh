#!/usr/bin/env bash
# 실행기와 디스크를 공유하지 않는 VM을 두 번 기동합니다. 게스트에는 네트워크 카드가 없습니다.
set -euo pipefail
[[ ${RUNNER_ENVIRONMENT:-} = github-hosted && ${GITHUB_ACTIONS:-} = true ]]
work=$(mktemp -d "$RUNNER_TEMP/boot.XXXXXXXX")
cp deploy/check-ci-guest.py "$work/test.py"
tar -xzf "$RUNNER_TEMP/dist/home-server-monitor-linux-$ARCH.tar.gz" -C "$work" --strip-components=1
cd "$work"
case "$ARCH" in
    amd64)
        sha=04e8f2461a16a44e78a370284471f29616cdd9baf1893df25807b71f985b6c94
        vm=(qemu-system-x86_64 -machine q35 -cpu max -accel tcg)
        if [[ -r /dev/kvm && -w /dev/kvm ]]; then
            vm=(qemu-system-x86_64 -machine q35 -cpu host -accel kvm)
        fi ;;
    arm64)
        sha=50e24e1fb79e89116e939d90aa7738f7af48c442fa1bc2510131e0b39c50348e
        vm=(qemu-system-aarch64 -machine virt -bios /usr/share/qemu-efi-aarch64/QEMU_EFI.fd)
        if [[ "$(uname -m)" = aarch64 && -r /dev/kvm && -w /dev/kvm ]]; then
            vm+=(-cpu host -accel kvm)
        else
            vm+=(-cpu cortex-a72 -accel tcg,thread=single)
        fi ;;
    *) exit 2 ;;
esac
curl -fsSL --retry 3 --max-time 240 "https://cloud-images.ubuntu.com/noble/current/noble-server-cloudimg-$ARCH.img" -o guest.img
echo "$sha  guest.img" | sha256sum -c -
# 네트워크 초기화 여부에 의존하지 않도록 새 VM의 루트 파티션에만 검사 유닛을 넣습니다.
qemu-img convert -f qcow2 -O raw guest.img disk.raw
read -r offset size < <(sfdisk --json disk.raw | python3 -c '
import json, sys
table = json.load(sys.stdin)["partitiontable"]
root = max(table["partitions"], key=lambda part: part["size"])
print(root["start"] * table["sectorsize"], root["size"] * table["sectorsize"])
')
mkdir rootfs
sudo mount -o "loop,offset=$offset,sizelimit=$size,nodev,nosuid,noexec" disk.raw rootfs
trap 'sudo umount rootfs' EXIT
[[ "$(findmnt -n -o FSTYPE -M "$work/rootfs")" == ext4 && -d rootfs/etc/systemd/system ]]
sudo touch rootfs/etc/cloud/cloud-init.disabled
# NIC가 없는 테스트 디스크에서만 DHCP 대기를 생략합니다.
sudo ln -sf /dev/null rootfs/etc/systemd/system/systemd-networkd-wait-online.service
sudo install -d -m 0755 rootfs/opt/hsm-ci
sudo cp -a bin deploy web start.sh install.sh ARCH test.py rootfs/opt/hsm-ci/
cat > hsm-ci.service <<UNIT
[Unit]
Description=Offline guest boot check
After=local-fs.target network-online.target
ConditionPathExists=/opt/hsm-ci/test.py
SuccessAction=poweroff
FailureAction=poweroff

[Service]
Type=exec
WorkingDirectory=/opt/hsm-ci
ExecStart=/usr/bin/python3 -u /opt/hsm-ci/test.py
StandardOutput=append:/var/log/hsm-ci-test.log
StandardError=inherit
RuntimeMaxSec=690
UMask=0077
UNIT
sudo install -m 0644 hsm-ci.service rootfs/etc/systemd/system/hsm-ci.service
sudo mkdir -p rootfs/etc/systemd/system/multi-user.target.wants
sudo ln -s ../hsm-ci.service rootfs/etc/systemd/system/multi-user.target.wants/hsm-ci.service
sudo umount rootfs
trap - EXIT
for n in 1 2; do
    echo "Starting $ARCH boot $n on $(uname -m) with ${vm[*]}"
    result=0
    timeout -k 10s 800s "${vm[@]}" -m 2048 -smp 2 -nic none -display none -monitor none \
        -object rng-random,id=entropy,filename=/dev/urandom -device virtio-rng-pci,rng=entropy \
        -serial "file:boot$n.log" -no-reboot -drive file=disk.raw,format=raw,if=virtio || result=$?
    sudo mount -o "loop,offset=$offset,sizelimit=$size,ro,noload,nodev,nosuid,noexec" disk.raw rootfs
    trap 'sudo umount rootfs' EXIT
    sudo cat rootfs/var/log/hsm-ci-test.log > "checks$n.log" || true
    sudo umount rootfs
    trap - EXIT
    first=1
    if [[ "$n" == 2 ]]; then first=$((1 + $(wc -l < checks1.log))); fi
    tail -n "+$first" "checks$n.log" | grep '^HSM-TEST ' || true
    if [[ "$result" != 0 ]] || ! grep -q "^HSM-TEST PASS boot $n$" "checks$n.log"; then
        grep -aiE 'hsm-ci|failed to start|kernel panic|reached target|Traceback|Error:|failed to mount' "boot$n.log" | tail -20 || true
        exit 1
    fi
done
