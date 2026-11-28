#!/usr/bin/env bash
# Prüft den Agent auf einem echten Rocky Linux 9 mit SELinux im Modus enforcing.
# Die VM läuft in einem Wegwerf-Container (QEMU mit /dev/kvm), auf dem Host wird
# nichts installiert. Braucht KVM und Internet für das Cloud-Image (~650 MB).
#
#   tools/selinux-vm/run.sh path/to/opspulse-agent   (statisch, musl)
set -euo pipefail
AGENT="$(realpath "${1:?Pfad zum statischen opspulse-agent}")"
HERE="$(cd "$(dirname "$0")" && pwd)"
CACHE="${SELINUX_VM_CACHE:-$HOME/.cache/opspulse-selinux-vm}"
mkdir -p "$CACHE"
cp "$AGENT" "$CACHE/opspulse-agent"
cp "$HERE"/{inner.sh,user-data,meta-data,agent.toml,client.py} "$CACHE/"
cat > "$CACHE/vm.sh" <<'INNER'
set -e
apt-get update -qq >/dev/null && apt-get install -y -qq qemu-system-x86 qemu-utils genisoimage curl python3 >/dev/null 2>&1
cd /vm
[ -f rocky.qcow2 ] || curl -fsSL -o rocky.qcow2 https://dl.rockylinux.org/pub/rocky/9/images/x86_64/Rocky-9-GenericCloud-Base.latest.x86_64.qcow2
rm -f overlay.qcow2 console.log
qemu-img create -q -f qcow2 -b rocky.qcow2 -F qcow2 overlay.qcow2 10G
genisoimage -quiet -output seed.iso -volid cidata -joliet -rock user-data meta-data
python3 -m http.server 8000 --bind 0.0.0.0 >/dev/null 2>&1 &
# -cpu host: RHEL 9 braucht x86-64-v2, die QEMU-Standard-CPU hat das nicht.
timeout 900 qemu-system-x86_64 -enable-kvm -cpu host -m 2048 -smp 2 -nographic -serial file:console.log \
  -drive file=overlay.qcow2,if=virtio -cdrom seed.iso -netdev user,id=n0 -device virtio-net-pci,netdev=n0 >/dev/null 2>&1 || true
tr -d '\r' < console.log | sed -n '/^=== GROUND TRUTH/,/^=== DONE/p' \
  | grep -av '^+ ' | grep -avE '^\[ *[0-9]+\.[0-9]+\]|^\s*$|login:|Activate the web|^Rocky Linux 9|^Kernel 5'
INNER
RT="${CONTAINER_RUNTIME:-$(command -v docker || command -v podman)}"
"$RT" run --rm --device /dev/kvm -v "$CACHE:/vm" docker.io/library/debian:trixie bash /vm/vm.sh
