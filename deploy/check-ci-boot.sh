#!/usr/bin/env bash
# 실행기와 디스크를 공유하지 않는 VM을 두 번 기동합니다. 게스트에는 네트워크 카드가 없습니다.
set -euo pipefail
[[ ${RUNNER_ENVIRONMENT:-} = github-hosted && ${GITHUB_ACTIONS:-} = true ]]
work=$(mktemp -d "$RUNNER_TEMP/boot.XXXXXXXX")
cp deploy/check-ci-guest.py "$work/test.py"
cp "$RUNNER_TEMP/dist/home-server-monitor-linux-$ARCH.tar.gz" "$work/app.tgz"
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
        vm=(qemu-system-aarch64 -machine virt -cpu max -accel tcg -bios /usr/share/qemu-efi-aarch64/QEMU_EFI.fd) ;;
    *) exit 2 ;;
esac
curl -fsSL --retry 3 --max-time 240 "https://cloud-images.ubuntu.com/noble/current/noble-server-cloudimg-$ARCH.img" -o guest.img
echo "$sha  guest.img" | sha256sum -c -
qemu-img resize -f qcow2 guest.img 5G

# 첫 부팅에만 설치합니다. 이후 cloud-init의 per-boot 단계는 검사만 수행합니다.
printf 'instance-id: hsm-ci-324c467\nlocal-hostname: hsm-ci\n' > meta-data
cat > user-data <<'FIRST'
#!/bin/bash
set -eu
test "$(cat /var/lib/cloud/data/instance-id)" = hsm-ci-324c467
echo 'HSM-TEST seed detected' >/dev/console
mkdir -p /opt/hsm-ci/seed
cd /opt/hsm-ci
mount -o ro /dev/disk/by-label/cidata seed
tar -xzf seed/app.tgz --strip-components=1
cp seed/test.py .
umount seed
cat >/var/lib/cloud/scripts/per-boot/check-hsm <<'CHECK'
#!/bin/bash
set -eu
test "$(cat /var/lib/cloud/data/instance-id)" = hsm-ci-324c467
cd /opt/hsm-ci
trap 'systemctl --no-block poweroff' EXIT
python3 -u test.py >/dev/console 2>&1
CHECK
chmod 0700 /var/lib/cloud/scripts/per-boot/check-hsm
/var/lib/cloud/scripts/per-boot/check-hsm
FIRST
genisoimage -quiet -o seed.iso -volid cidata -joliet -rock user-data meta-data app.tgz test.py
for n in 1 2; do
    echo "Starting $ARCH boot $n"
    result=0
    timeout -k 10s 540s "${vm[@]}" -m 2048 -smp 2 -nic none -display none -monitor none \
        -serial "file:boot$n.log" -no-reboot -drive file=guest.img,format=qcow2,if=virtio \
        -drive file=seed.iso,format=raw,if=virtio,readonly=on || result=$?
    grep -aE 'HSM-TEST ' "boot$n.log" | tr -d '\r' || true
    if [[ "$result" != 0 ]] || ! grep -aq "HSM-TEST PASS boot $n" "boot$n.log"; then
        grep -aiE 'failed to start|kernel panic|cloud-init.*(error|warning)|Traceback|Error:|failed to mount' "boot$n.log" | tail -20 || true
        exit 1
    fi
done
