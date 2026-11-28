#!/usr/bin/env bash
# OpsPulse installieren: Host-Agent (systemd) und Server (rootless Podman-Quadlet).
#
# Aufruf als root im Repository-Verzeichnis:
#   deploy/install.sh [--user opspulse] [--image localhost/opspulse:latest]
#                     [--agent-binary PFAD] [--build] [--install-packages]
#
#   --user              Benutzer, unter dem der Server-Container rootless läuft (wird angelegt).
#   --image             Image des Servers. Mit --build wird es aus diesem Repository gebaut.
#   --agent-binary      Agent-Programm von hier statt aus dem Image nehmen.
#   --image-archive     Image aus einer Datei laden (podman save), für Hosts ohne Internet.
#   --install-packages  podman (und auf RHEL policycoreutils-python-utils) installieren, falls es fehlt.
#
# Das Skript ist wiederholbar: vorhandene Konfiguration (/etc/opspulse/agent.toml,
# Secret, Datenverzeichnis) bleibt unangetastet.
set -euo pipefail

SVC_USER=opspulse
IMAGE=localhost/opspulse:latest
AGENT_BIN=""
IMAGE_ARCHIVE=""
BUILD=0
INSTALL_PKGS=0
REPO_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
# Befehle als Dienstbenutzer dürfen nicht im (für ihn unlesbaren) Repository starten.
cd /

while [[ $# -gt 0 ]]; do
  case "$1" in
    --user) SVC_USER="$2"; shift 2 ;;
    --image) IMAGE="$2"; shift 2 ;;
    --agent-binary) AGENT_BIN="$2"; shift 2 ;;
    --image-archive) IMAGE_ARCHIVE="$2"; shift 2 ;;
    --build) BUILD=1; shift ;;
    --install-packages) INSTALL_PKGS=1; shift ;;
    -h|--help) sed -n '2,16p' "$0"; exit 0 ;;
    *) echo "Unbekannte Option: $1" >&2; exit 2 ;;
  esac
done

say() { printf '\n==> %s\n' "$*"; }
die() { printf 'Fehler: %s\n' "$*" >&2; exit 1; }

[[ $EUID -eq 0 ]] || die "bitte als root ausführen"
[[ "$SVC_USER" =~ ^[a-z_][a-z0-9_-]{0,31}$ ]] || die "ungültiger Benutzername: $SVC_USER"

# --- Distribution -----------------------------------------------------------------
. /etc/os-release
FAMILY=other
for id in ${ID:-} ${ID_LIKE:-}; do
  case "$id" in
    rhel|fedora|centos|rocky|almalinux|ol) FAMILY=redhat; break ;;
    debian|ubuntu) FAMILY=debian; break ;;
  esac
done
say "Distribution: ${PRETTY_NAME:-unbekannt} (Familie: $FAMILY)"

SELINUX=0
if command -v getenforce >/dev/null 2>&1 && [[ "$(getenforce)" != "Disabled" ]]; then
  SELINUX=1
  say "SELinux ist aktiv ($(getenforce))"
fi

if ! command -v podman >/dev/null 2>&1; then
  [[ $INSTALL_PKGS -eq 1 ]] || die "podman fehlt. Mit --install-packages installieren oder selbst nachinstallieren."
  say "Installiere podman"
  case "$FAMILY" in
    redhat) dnf install -y podman crun policycoreutils-python-utils ;;
    debian) apt-get update && apt-get install -y podman crun uidmap dbus-user-session ;;
    *) die "Paketinstallation für diese Distribution nicht vorgesehen" ;;
  esac
fi
PODMAN_VERSION="$(podman version --format '{{.Client.Version}}')"
say "Podman $PODMAN_VERSION"
case "$PODMAN_VERSION" in
  [0-3].*|4.[0-3].*) die "Quadlets brauchen Podman 4.4 oder neuer" ;;
esac

# --- Gruppe und Benutzer ----------------------------------------------------------------
say "Gruppe und Benutzer"
getent group opspulse >/dev/null || groupadd --system opspulse
if ! id "$SVC_USER" >/dev/null 2>&1; then
  # Heißt der Benutzer wie die Socket-Gruppe, wird sie seine Hauptgruppe
  # (useradd würde sonst an der schon vorhandenen Gruppe scheitern).
  if [[ "$SVC_USER" == opspulse ]]; then
    useradd --create-home --shell /usr/sbin/nologin --comment "OpsPulse" --gid opspulse "$SVC_USER"
  else
    useradd --create-home --shell /usr/sbin/nologin --comment "OpsPulse" "$SVC_USER"
  fi
fi
usermod -aG opspulse "$SVC_USER"
SVC_UID="$(id -u "$SVC_USER")"
SVC_HOME="$(getent passwd "$SVC_USER" | cut -d: -f6)"
grep -q "^$SVC_USER:" /etc/subuid || usermod --add-subuids 200000-265535 "$SVC_USER"
grep -q "^$SVC_USER:" /etc/subgid || usermod --add-subgids 200000-265535 "$SVC_USER"
loginctl enable-linger "$SVC_USER"
# Warten, bis der User-Manager läuft (Linger startet ihn).
for _ in $(seq 1 20); do
  [[ -S "/run/user/$SVC_UID/bus" ]] && break
  sleep 0.5
done
[[ -S "/run/user/$SVC_UID/bus" ]] || die "User-Manager von $SVC_USER startet nicht (loginctl enable-linger?)"

as_user() {
  runuser -u "$SVC_USER" -- env XDG_RUNTIME_DIR="/run/user/$SVC_UID" \
    DBUS_SESSION_BUS_ADDRESS="unix:path=/run/user/$SVC_UID/bus" HOME="$SVC_HOME" "$@"
}

# --- Image ----------------------------------------------------------------------
if [[ $BUILD -eq 1 ]]; then
  say "Baue $IMAGE (dauert beim ersten Mal einige Minuten)"
  # Der Build läuft als $SVC_USER, der das Repository (oft unter /root) nicht
  # lesen darf. Deshalb den Build-Kontext in ein Verzeichnis des Benutzers kopieren.
  CTX="$(runuser -u "$SVC_USER" -- mktemp -d -p "$SVC_HOME" opspulse-build.XXXXXX)"
  tar -C "$REPO_DIR" --exclude=./target --exclude=./frontend/node_modules \
      --exclude=./frontend/dist --exclude=./.git -cf - . \
    | runuser -u "$SVC_USER" -- tar -C "$CTX" -xf -
  as_user podman build -t "$IMAGE" -f "$CTX/Containerfile" "$CTX"
  rm -rf "$CTX"
fi
if [[ -n "$IMAGE_ARCHIVE" ]]; then
  [[ -r "$IMAGE_ARCHIVE" ]] || die "Image-Archiv $IMAGE_ARCHIVE nicht lesbar"
  say "Lade Image aus $IMAGE_ARCHIVE"
  # Der Dienstbenutzer liest aus stdin, so muss er die Datei selbst nicht lesen dürfen.
  as_user podman load < "$IMAGE_ARCHIVE"
fi
as_user podman image exists "$IMAGE" || die "Image $IMAGE fehlt für $SVC_USER (--build oder podman pull)"

# --- Agent ----------------------------------------------------------------------
say "Host-Agent"
TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT
if [[ -z "$AGENT_BIN" ]]; then
  CID="$(as_user podman create "$IMAGE")"
  as_user podman cp "$CID:/usr/local/bin/opspulse-agent" - | tar -x -C "$TMP"
  as_user podman rm "$CID" >/dev/null
  AGENT_BIN="$TMP/opspulse-agent"
fi
install -m 0755 "$AGENT_BIN" /usr/local/bin/opspulse-agent
[[ $SELINUX -eq 1 ]] && restorecon -F /usr/local/bin/opspulse-agent

install -d -m 0755 /etc/opspulse
if [[ ! -f /etc/opspulse/agent.toml ]]; then
  sed -e "s/^allowed_peer_uids = \[\]/allowed_peer_uids = [$SVC_UID]/" \
      -e "s/^quadlet_users = \[\]/quadlet_users = [\"$SVC_USER\"]/" \
      "$REPO_DIR/deploy/agent.toml.example" > /etc/opspulse/agent.toml
  chmod 0640 /etc/opspulse/agent.toml
  echo "  /etc/opspulse/agent.toml angelegt (allow_mutations = false, nur lesend)"
else
  echo "  /etc/opspulse/agent.toml existiert, bleibt unverändert"
fi
/usr/local/bin/opspulse-agent --config /etc/opspulse/agent.toml --check-config

install -m 0644 "$REPO_DIR/deploy/opspulse-agent.service" /etc/systemd/system/opspulse-agent.service
[[ $SELINUX -eq 1 ]] && restorecon -F /etc/systemd/system/opspulse-agent.service
systemctl daemon-reload
systemctl enable opspulse-agent.service >/dev/null
systemctl restart opspulse-agent.service
systemctl is-active --quiet opspulse-agent.service || die "opspulse-agent läuft nicht: journalctl -u opspulse-agent"
echo "  opspulse-agent läuft, Socket: /run/opspulse/agent.sock"

# --- Server (rootless) --------------------------------------------------------------
say "Server-Container für $SVC_USER"
as_user systemctl --user enable --now podman.socket >/dev/null
if ! as_user podman secret exists opspulse-secret-key 2>/dev/null; then
  head -c 32 /dev/urandom | base64 | tr -d '\n' | as_user podman secret create opspulse-secret-key - >/dev/null
  echo "  Secret opspulse-secret-key angelegt (sichere es mit: podman secret inspect --showsecret)"
fi
# Als der Benutzer anlegen, damit auch die Zwischenverzeichnisse ihm gehören.
runuser -u "$SVC_USER" -- mkdir -p -m 0700 "$SVC_HOME/.local/share/opspulse"
runuser -u "$SVC_USER" -- mkdir -p "$SVC_HOME/.config/containers/systemd"
QUADLET="$SVC_HOME/.config/containers/systemd/opspulse.container"
if [[ ! -f "$QUADLET" ]]; then
  sed -e "s#^Image=.*#Image=$IMAGE#" "$REPO_DIR/deploy/opspulse.container" > "$QUADLET"
  chown "$SVC_USER:$(id -gn "$SVC_USER")" "$QUADLET"
else
  echo "  $QUADLET existiert, bleibt unverändert"
fi
as_user systemctl --user daemon-reload
as_user systemctl --user restart opspulse.service
sleep 3
as_user systemctl --user is-active --quiet opspulse.service || die "opspulse läuft nicht: journalctl --user -M $SVC_USER@ -u opspulse"

say "Fertig"
cat <<EOF
  Oberfläche:   http://127.0.0.1:7480 (für den Zugriff von außen Caddy davorsetzen)
  Erster Login: Benutzer "admin"; das Startpasswort steht einmalig im Log:
                journalctl --user -M $SVC_USER@ -u opspulse | grep 'initial admin'
  Agent-Rechte: /etc/opspulse/agent.toml (allow_mutations, unit_allowlist, drift_paths),
                danach: systemctl restart opspulse-agent
EOF
