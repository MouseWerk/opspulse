# Changelog

All notable changes to OpsPulse. The format follows [Keep a Changelog](https://keepachangelog.com/),
versions follow [Semantic Versioning](https://semver.org/).

## [0.2.1] - 2026-11-29

### Fixed
- No layout shift while a page loads: the frame waits for the system status before it shows the
  page, the status line and the top bar, so notices ("Steuerbefehle sind abgeschaltet"), the host
  name and status segments no longer push the content down or sideways. Updates and Settings put
  their content in place in one step once the data has arrived. CLS per page is now below 0.02
  (before up to 0.27).
- Sticky page header: title and tabs no longer overlap at 768 px.
- Focus rings stay visible on sortable column headers and in the read-only code view.
- Touch targets on phones are at least 44 px: disclosure toggles, checkboxes, row actions, sortable
  column headers, breadcrumbs, links in tables and lists, and switches (invisible hit areas, the
  layout stays the same).

## [0.2.0] - 2026-11-29

### Added
- Offline bundle in every release (`opspulse-offline-<version>-x86_64.tar.gz`): container image,
  `deploy/` with `install.sh` and `INSTALL-OFFLINE.md` for Podman and Docker, with checksums. The
  image archive now also carries the tag `localhost/opspulse:latest` that `install.sh` and the
  quadlet expect, so it installs on a host without network access without retagging.
- Sidebar toggle between full width and icon rail (from 768 px), remembered per browser.
- Navigation drawer on phones: "Mehr" opens the full navigation instead of only the command palette.
- Sticky page header on desktop: title, tabs and filters (time range, state, search) stay at the top,
  only the content scrolls.
- Pinned units can be reordered in one transaction (`PUT /api/v1/systemd/managed/order`).
- `crates/fake-agent`: test agent that speaks the agent protocol with fixed data and a minimal
  Docker-compatible API, so the UI tests see full pages without a real host. Never installed.
- `tools/e2e/run.sh`: runs the UI tests against a fresh server with the fake agent.
- Accessibility tests with axe-core (WCAG 2.2 A and AA) on every page in both themes.
- Pixel comparison against baselines at 390 and 1440 px (baselines from the Playwright container).
- CI job `e2e` in the Playwright image; manual job `e2e-baselines` for new baselines.
- `tools/selinux-vm`: the agent on Rocky Linux 9 with SELinux enforcing in a VM.

### Changed
- Login page redesigned: instance notice as a terminal card with the pulse line of the logo,
  fields with icons, show password, caps lock hint, full-width sign-in button.
- Sidebar: header and footer stay fixed and only the entries scroll, with a fade at the edges;
  account with name and role in the footer; tooltips and an alert dot in the icon rail; denser
  entries on short screens.
- Pages: times and sources on one line in tables, lists without a selection use the full width,
  empty charts say so instead of showing an empty area, percentage axes in steps of 25, identifiers
  break after `.`, `_` and `/` instead of mid-word, the search field gets its own line on phones,
  tabs wrap on narrow screens, mount paths stay on one line, a proper 404 page.
- `tools/distro-test` prefers Docker and reports network failures inside the test containers.

### Fixed
- The sidebar was cut off at the bottom on short windows (account and sign-out unreachable) and
  squeezed the search field to 18 px.
- Labels of form fields with their own `id` pointed nowhere (the password field on the login page
  had no accessible name).
- Accessibility: sidebar search announced a different name than it shows, meters had no name,
  links in running text were recognisable by colour only, the ping address could not be reached
  by keyboard, the file picker had no label, chips and sortable column headers were below 24 px.
- Focus rings were cut off inside scrolling areas (sidebar, tables, tabs, status line).
- Touch targets on phones below 44 px (tabs, chips, column headers).
- After closing the navigation drawer, focus returns to "Mehr".
- Error messages inside panels no longer draw a second frame.
- The read-only Caddyfile view on phones scrolls instead of cutting long lines off.

## [0.1.0] - 2026-11-28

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
