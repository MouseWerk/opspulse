#!/usr/bin/env bash
# Prüft den statisch gebauten Agent gegen echte Distributionen in Containern:
# os-release, Paketmanager (dnf4, dnf5, apt) und firewalld. Nur lesend; die
# Container sind Wegwerf-Container mit eigenem Netz-Namespace.
#
#   tools/distro-test/run.sh path/to/opspulse-agent   (statisch, musl)
#
# Ein Paket wird vorher heruntergestuft, damit Updates und Security-Advisories
# wirklich vorhanden sind. Die Ausgabe des Agents steht neben der Ausgabe des
# Paketmanagers selbst und lässt sich direkt vergleichen.
set -euo pipefail
AGENT="$(realpath "${1:?Pfad zum statischen opspulse-agent}")"
HERE="$(cd "$(dirname "$0")" && pwd)"
WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT
cp "$AGENT" "$WORK/opspulse-agent"
cp "$HERE/agent.toml" "$HERE/client.py" "$WORK/"
# Laufzeit wählbar; ohne Angabe docker, sonst podman. Die Container brauchen
# Internet für die Paketlisten (eine Host-Firewall wie ufw kann das Netz von
# podman blockieren, dann CONTAINER_RUNTIME=docker setzen oder freigeben).
RT="${CONTAINER_RUNTIME:-$(command -v docker || command -v podman)}"

start_agent='/t/opspulse-agent --config /t/agent.toml >/tmp/agent.log 2>&1 & sleep 1'

echo "== Rocky Linux 9 (dnf4)"
"$RT" run --rm -v "$WORK:/t:ro" docker.io/rockylinux/rockylinux:9 bash -c "
  dnf -y -q install python3 >/dev/null 2>&1 || { echo \"python3 nicht installierbar (Netz?)\"; exit 1; }
  echo \"dnf: \$(dnf -q check-update 2>/dev/null | grep -c '\.') Updates, \$(dnf -q updateinfo list --security 2>/dev/null | wc -l) Security-Zeilen\"
  $start_agent; python3 /t/client.py host_info update_check reboot_status"

echo "== Fedora 42 (dnf5)"
"$RT" run --rm -v "$WORK:/t:ro" registry.fedoraproject.org/fedora:42 bash -c "
  dnf -y -q install python3 >/dev/null 2>&1 || { echo \"python3 nicht installierbar (Netz?)\"; exit 1; }; dnf -y -q downgrade curl libcurl >/dev/null 2>&1 || true
  echo \"dnf5: \$(dnf -q check-update 2>/dev/null | grep -c '\.') Updates\"
  $start_agent; python3 /t/client.py host_info update_check"

echo "== Ubuntu 24.04 (apt)"
"$RT" run --rm -v "$WORK:/t:ro" docker.io/library/ubuntu:24.04 bash -c "
  apt-get update -qq >/dev/null && apt-get install -y -qq python3 >/dev/null 2>&1 || { echo \"python3 nicht installierbar (Netz?)\"; exit 1; }
  echo \"apt: \$(apt list --upgradable 2>/dev/null | grep -c upgradable) Updates\"
  $start_agent; python3 /t/client.py host_info update_check"

echo "== Rocky Linux 9 mit firewalld (privilegiert, eigener Netz-Namespace)"
"$RT" run --rm --privileged -v "$WORK:/t:ro" docker.io/rockylinux/rockylinux:9 bash -c "
  dnf -y -q install firewalld python3 dbus-daemon >/dev/null 2>&1 || { echo \"Pakete nicht installierbar (Netz?)\"; exit 1; }
  mkdir -p /run/dbus && dbus-daemon --system --fork
  (firewalld --nofork --nopid >/tmp/fw.log 2>&1 &)
  for _ in \$(seq 1 30); do firewall-cmd --state >/dev/null 2>&1 && break; sleep 1; done
  firewall-cmd -q --permanent --zone=public --add-service=https
  firewall-cmd -q --permanent --zone=public --add-port=7480/tcp
  firewall-cmd -q --permanent --zone=public --add-rich-rule='rule family=\"ipv4\" source address=\"10.0.0.0/8\" service name=\"ssh\" accept'
  firewall-cmd -q --reload
  firewall-cmd --zone=public --list-all
  $start_agent; python3 /t/client.py firewall_status"
