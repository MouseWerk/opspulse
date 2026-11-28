# OpsPulse

Self-hosted control plane for Linux servers, built for the RHEL family (RHEL, Rocky Linux,
AlmaLinux, Fedora Server) and Debian/Ubuntu: Podman and systemd quadlets, Caddy, systemd units,
host telemetry, update and reboot radar, firewall and SELinux status, heartbeats, TLS radar,
config drift, file drop, webhook relay and an append-only audit log.

Work in progress. The workspace, the server/agent IPC protocol and the database schema are in
place; the agent, server, frontend and deployment files follow.

## Layout

```
crates/shared   IPC protocol, validated identifiers, framing
crates/agent    privileged host daemon on /run/opspulse/agent.sock (no network port)
crates/server   web UI, REST/SSE API, SQLite (migrations in crates/server/migrations)
```

## Development

```
cargo test --workspace
cargo clippy --workspace --all-targets
```
