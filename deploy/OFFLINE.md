# OpsPulse @VERSION@: installation without network access

This bundle holds everything a host without internet access needs:

| File | Content |
|---|---|
| `opspulse-image.tar` | Container image (server and agent), tagged `localhost/opspulse:latest` and `ghcr.io/mousewerk/opspulse:latest` |
| `deploy/` | `install.sh`, quadlet, agent unit, example agent config, `opspulse-ping`, Docker socket proxy config |
| `SHA256SUMS` | Checksums of the files above |

Requirements on the host: x86_64, RHEL 9 or newer (Rocky, Alma, Fedora) or Debian 12 / Ubuntu 22.04 or
newer, with Podman 4.4 or newer already installed (or Docker, see below). OpsPulse itself loads
nothing from the internet at runtime.

## 1. Copy and check

```bash
# on a machine with internet access
curl -LO https://github.com/MouseWerk/opspulse/releases/download/@VERSION@/opspulse-offline-@VERSION@-x86_64.tar.gz
curl -LO https://github.com/MouseWerk/opspulse/releases/download/@VERSION@/SHA256SUMS
sha256sum -c --ignore-missing SHA256SUMS

# copy the .tar.gz to the offline host (USB stick, scp over the internal network, ...), then there:
tar -xzf opspulse-offline-@VERSION@-x86_64.tar.gz
cd opspulse-offline-@VERSION@-x86_64
sha256sum -c SHA256SUMS
```

## 2a. Install with Podman (recommended)

```bash
sudo deploy/install.sh --image-archive opspulse-image.tar
```

The script creates the service user `opspulse`, loads the image, copies the agent out of it, installs
`/etc/opspulse/agent.toml` (read only) and the agent unit, and starts the server as a rootless quadlet
on `127.0.0.1:7480`. The start password of `admin` is printed once:

```bash
journalctl --user -M opspulse@ -u opspulse | grep 'initial admin'
```

## 2b. Install with Docker

```bash
docker load -i opspulse-image.tar

# agent from the image onto the host
cid=$(docker create localhost/opspulse:latest)
sudo docker cp "$cid:/usr/local/bin/opspulse-agent" /usr/local/bin/opspulse-agent
docker rm "$cid"
sudo groupadd --system opspulse
sudo install -d -m 0755 /etc/opspulse
sudo install -m 0640 -g opspulse deploy/agent.toml.example /etc/opspulse/agent.toml
# in /etc/opspulse/agent.toml: allowed_peer_uids = [10480]   (the UID the container runs as, see below)
sudo install -m 0644 deploy/opspulse-agent.service /etc/systemd/system/
sudo systemctl daemon-reload && sudo systemctl enable --now opspulse-agent

# server
sudo install -d -o 10480 -g 10480 /var/lib/opspulse
docker run -d --name opspulse --restart unless-stopped \
  -p 127.0.0.1:7480:7480 \
  -v /var/lib/opspulse:/data -v /run/opspulse:/run/opspulse \
  --user 10480:10480 --group-add "$(getent group opspulse | cut -d: -f3)" \
  --read-only --tmpfs /tmp --cap-drop ALL --security-opt no-new-privileges \
  -e OPSPULSE_SECRET_KEY="$(head -c 32 /dev/urandom | base64)" \
  -e OPSPULSE_PODMAN_SOCKET= -e OPSPULSE_COOKIE_SECURE=false \
  localhost/opspulse:latest
docker logs opspulse | grep 'initial admin'
```

Keep the secret key: it encrypts the stored credentials of notification targets. To let OpsPulse
see the Docker containers, put the filtering socket proxy in front of the Docker socket as
described in the README (`deploy/docker-socket-proxy.cfg`); never mount `/var/run/docker.sock`
directly.

Publish the port only on `127.0.0.1` or on a VPN address, never on `0.0.0.0`: ports of containers
bypass the host firewall.

## 3. Update to a newer version

Copy the new bundle over and load the image again; data and configuration stay.

```bash
# Podman
sudo -u opspulse podman load -i opspulse-image.tar
sudo systemctl --user -M opspulse@ restart opspulse
# Docker
docker load -i opspulse-image.tar && docker rm -f opspulse   # then the docker run line from 2b again
```

Replace the agent as well when the release notes say so (`/usr/local/bin/opspulse-agent`, then
`systemctl restart opspulse-agent`).

## Without a package mirror

Update and security checks report what the local dnf or apt mirror offers. Without a mirror these
lists stay empty instead of failing.
