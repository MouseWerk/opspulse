# Changelog

All notable changes to OpsPulse. The format follows [Keep a Changelog](https://keepachangelog.com/),
versions follow [Semantic Versioning](https://semver.org/).

## [0.1.0] - unreleased

First release.

### Server and web interface
- Overview with host status, open alerts, per-module summary and pulse bands; live updates over SSE.
- Containers (Podman or Docker API): list with CPU, memory, health, restart count, ports;
  detection of unhealthy containers and restart loops; live logs; start, stop, restart.
- Quadlets: list, read, edit with validation through the quadlet generator.
- Caddy: editor with validation before applying, versioned history with diff and rollback,
  comparison of any two versions, generated routes with container suggestions and preview,
  certificate list. Works with Caddy as
  a host service or inside a Docker/Podman container.
- systemd: pinned units with alerting, all units, unit detail, journal with live follow, loading
  older entries and gap-free resume after a disconnect.
- Host: telemetry with history, listening ports with process, update and reboot radar (dnf4,
  dnf5, apt), firewall (firewalld, ufw, nftables), SELinux, sessions, failed logins.
- Heartbeats for cron jobs, backups and timers with exit codes, runtime and log payload.
- TLS radar for HTTPS, SMTPS, IMAPS and STARTTLS (SMTP, IMAP, POP3, LDAP) with staged warnings.
- Config drift with baseline, revisions and diffs.
- File drop with short links, expiry, optional password and download limit.
- Webhook relay to Teams, Mattermost, Matrix, e-mail and generic webhooks, with a retry queue.
- Alerts with notification rules and reminders.
- Append-only audit log with a hash chain, verification and export (CSV, JSONL) that can be
  verified outside OpsPulse.
- Users with roles (viewer, operator, admin), API tokens with scopes, forced password change.
- Export API for dashboards (flat JSON for Kalzit and others, Prometheus text format).
- Command palette, keyboard navigation, light and dark theme, mobile layout. No external
  requests at runtime.

### Host agent
- Typed requests over a Unix socket, peer UID check, read-only unless `allow_mutations = true`.
- No shell: fixed argument lists, empty environment, timeouts and output limits.
- Hardened systemd unit.

### Deployment
- Container image with statically linked binaries (runs on RHEL 9 and newer glibc hosts alike).
- Rootless Podman quadlet, install script for the RHEL family and Debian/Ubuntu, offline
  installation from an image archive, filtering Docker socket proxy configuration,
  `opspulse-ping` helper for cron jobs.

### Quality
- Layout test suite (Playwright): every screen at six widths and both themes, overlap, hover,
  focus, dialogs; build check against external references.
- `tools/distro-test`: the agent against Rocky Linux 9 (dnf4), Fedora 42 (dnf5), Ubuntu 24.04 (apt)
  and a live firewalld.
