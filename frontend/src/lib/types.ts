// Antworttypen der API. Quelle: crates/server/src/api und crates/shared/src/model.

export type Role = 'viewer' | 'operator' | 'admin';

export interface Me {
  id: number;
  username: string;
  display_name: string;
  role: Role;
  must_change_password: boolean;
  csrf_token: string;
  auth: string;
}

export interface HostCapabilities {
  systemd: boolean; podman: boolean; caddy: boolean; firewalld: boolean; ufw: boolean;
  nftables: boolean; selinux: boolean; dnf: boolean; apt: boolean;
}
export interface HostInfo {
  hostname: string;
  distro: { id: string; name: string; pretty_name: string; version_id: string | null; family: string; kernel_release: string; architecture: string };
  agent_version: string;
  protocol_version: number;
  boot_time: string;
  uptime_secs: number;
  capabilities: HostCapabilities;
  mutations_allowed: boolean;
  unit_allowlist: string[];
  quadlet_users: string[];
}
export interface SystemStatus {
  version: string;
  protocol_version: number;
  read_only: boolean;
  started_at: string;
  agent: { reachable: boolean; error: string | null; host: HostInfo | null };
  podman: { enabled: boolean; reachable: boolean; error: string | null; engine: string | null; version: string | null };
}

export interface DiskUsage { mount_point: string; device: string; fs_type: string; total_bytes: number; available_bytes: number; read_only: boolean }
export interface HostMetrics {
  collected_at: string;
  cpu: { logical_cores: number; usage_percent: number; per_core_percent: number[]; load_average: { one: number; five: number; fifteen: number } };
  memory: { total_bytes: number; used_bytes: number; available_bytes: number; swap_total_bytes: number; swap_used_bytes: number };
  disks: DiskUsage[];
  network: { interface: string; rx_bytes_total: number; tx_bytes_total: number }[];
}
export interface MetricPoint { t: string; cpu: number; load1: number; mem_used: number; mem_total: number; swap_used: number; swap_total: number }
export interface MetricsHistory { hours: number; bucket_seconds: number; points: MetricPoint[] }

export type Severity = 'info' | 'warning' | 'critical';
export interface Alert {
  id: number; source_type: string; source_ref: string; fingerprint: string; severity: Severity;
  state: 'firing' | 'resolved'; title: string; message: string; labels: unknown;
  first_fired_at: string; last_fired_at: string; resolved_at: string | null;
  acknowledged_at: string | null; acknowledged_by_user_id: number | null; last_notified_at: string | null;
}
export interface AlertRule {
  id: number; name: string; source_type: string | null; min_severity: Severity; target_id: number; target_name: string;
  notify_on_resolve: boolean; repeat_every_seconds: number | null; enabled: boolean; created_at: string;
}

export interface Overview {
  host: HostInfo | null;
  metrics: HostMetrics | null;
  agent_reachable: boolean;
  read_only: boolean;
  containers: { enabled: boolean; reachable: boolean; total: number; running: number; stopped: number; zombies: { id: string; name: string; reason: string }[] };
  heartbeats: Record<string, number>;
  tls: Record<string, number>;
  tls_next_expiries: { id: number; name: string; host: string; port: number; not_after: string | null; status: string }[];
  drift: Record<string, number>;
  alerts: { by_severity: Partial<Record<Severity, number>>; firing: Alert[] };
  updates: { checked_at: string; manager: string; pending: number; security: number; reboot_required: boolean } | null;
  caddy: { active_snapshot_id: number | null; last_synced_at: string | null } | null;
}

export interface Settings {
  metrics_retention_days: number; history_retention_days: number; update_check_hours: number;
  disk_warn_percent: number; disk_critical_percent: number;
  container_alerts: boolean; unit_alerts: boolean; update_alerts: boolean;
}

export interface ListeningPort { protocol: 'tcp' | 'udp'; address: string; port: number; process: { pid: number; name: string; user: string | null; unit: string | null } | null }
export interface PendingUpdate { name: string; arch: string | null; installed_version: string | null; available_version: string; repository: string | null; security: boolean; advisory: string | null; severity: string | null }
export type RebootReason =
  | { kind: 'newer_kernel'; running: string; installed: string }
  | { kind: 'reboot_required_flag' }
  | { kind: 'core_packages_updated'; packages: string[] };
export interface RebootStatus { required: boolean; reasons: RebootReason[]; running_kernel: string; triggering_packages: string[]; checked_at: string }
export interface UpdateReport { manager: 'dnf' | 'apt'; checked_at: string; metadata_refreshed: boolean; updates: PendingUpdate[]; security_count: number; reboot: RebootStatus }

export interface FirewalldZone { name: string; active: boolean; target: string; interfaces: string[]; sources: string[]; services: string[]; ports: string[]; forward_ports: string[]; rich_rules: string[]; masquerade: boolean }
export interface UfwRule { number: number; to: string; action: string; from: string; ipv6: boolean; comment: string | null }
export interface NftChain { family: string; table: string; name: string; hook: string | null; priority: number | null; policy: string | null; rules: string[] }
export type FirewallDetail =
  | { backend: 'firewalld'; default_zone: string; zones: FirewalldZone[] }
  | { backend: 'ufw'; default_incoming: string; default_outgoing: string; default_routed: string; rules: UfwRule[] }
  | { backend: 'nftables'; chains: NftChain[] };
export interface FirewallBackendStatus { backend: 'firewalld' | 'ufw' | 'nftables'; installed: boolean; active: boolean; detail: FirewallDetail | null; error: string | null }
export interface FirewallReport { primary: string | null; backends: FirewallBackendStatus[] }
export interface SelinuxStatus { supported: boolean; current_mode: 'enforcing' | 'permissive' | 'disabled'; config_mode: string | null; policy: string | null; container_selinux: boolean | null; recent_denials: number | null }
export interface LoginSession { id: string; user: string; uid: number; tty: string | null; remote_host: string | null; service: string; class: string; state: string; started_at: string | null }
export interface FailedLogin { timestamp: string; kind: string; user: string | null; source_ip: string | null; source_port: number | null; service: string; source: string; raw: string }

export type ActiveState = 'active' | 'reloading' | 'inactive' | 'failed' | 'activating' | 'deactivating' | 'maintenance' | 'refreshing' | 'unknown';
export interface UnitSummary { name: string; description: string; load_state: string; active_state: ActiveState; sub_state: string; unit_file_state: string | null }
export interface UnitStatus {
  scope: { kind: 'system' } | { kind: 'user'; user: string };
  summary: UnitSummary;
  main_pid: number | null; active_enter_timestamp: string | null; memory_current_bytes: number | null;
  cpu_usage_nsec: number | null; tasks_current: number | null; restart_count: number | null; result: string | null;
  fragment_path: string | null; source_path: string | null;
  timer: { next_elapse: string | null; last_trigger: string | null; triggers_unit: string | null; persistent: boolean } | null;
}
export interface ManagedUnit { id: number; scope_kind: 'system' | 'user'; scope_user: string; unit_name: string; display_name: string; sort_order: number; alert_on_failed: boolean; created_at: string; state: UnitSummary | null }
export interface JournalEntry { cursor: string; timestamp: string; priority: string | null; unit: string | null; identifier: string | null; pid: number | null; message: string }
export interface JournalPage { entries: JournalEntry[]; last_cursor: string | null; truncated: boolean }

export type Zombie = { kind: 'unhealthy'; failing_streak?: number } | { kind: 'restart_loop'; restarts?: number; window_minutes?: number } | { kind: 'restarting' };
export interface ContainerPort { host_ip: string; host_port: number; container_port: number; protocol: string }
export interface ContainerInfo {
  id: string; short_id: string; name: string; image: string; image_id: string; state: string; status_text: string;
  created_at: string | null; started_at: string | null; finished_at: string | null; exit_code: number | null; oom_killed: boolean;
  uptime_secs: number | null; ports: ContainerPort[]; health: 'starting' | 'healthy' | 'unhealthy' | null; health_failing_streak: number | null;
  restart_count: number; cpu_percent: number | null; memory_bytes: number | null; memory_limit_bytes: number | null;
  systemd_unit: string | null; pod: string | null; labels: Record<string, string>; zombie: (Zombie & Record<string, unknown>) | null;
}
export interface ContainerList { refreshed_at: string | null; reachable: boolean; error: string | null; engine: string | null; version: string | null; containers: ContainerInfo[] }
export interface ContainerObservation { observed_at: string; state: string; health: string | null; restart_count: number; exit_code: number | null }
export interface ContainerDetail extends ContainerInfo { history: ContainerObservation[] }
export interface LogLine { timestamp: string | null; stream: 'stdout' | 'stderr'; line: string }

export interface QuadletEntry { scope: { kind: 'system' } | { kind: 'user'; user: string }; name: string; kind: string; path: string; size_bytes: number; sha256: string; modified_at: string | null; service_name: string; service_state: ActiveState | null }
export interface QuadletFile { entry: QuadletEntry; content: string }

export interface CaddyStatus { installed: boolean; version: string | null; service_state: ActiveState | null; admin_api_reachable: boolean; caddyfile_path: string }
export interface CaddyConfig { path: string; content: string; sha256: string; modified_at: string | null; active_snapshot_id: number | null; external_change_detected: boolean }
export interface CaddyValidation { valid: boolean; output: string; warnings: string[] }
export interface CaddySnapshot {
  id: number; created_at: string; author_name: string; source: 'editor' | 'routes' | 'rollback' | 'import' | 'external'; comment: string; sha256: string; size_bytes: number;
  parent_id: number | null; rollback_of_id: number | null; validation_status: 'valid' | 'invalid' | 'skipped'; apply_status: 'pending' | 'applied' | 'failed' | 'not_applied';
  apply_error: string | null; applied_at: string | null; reload_method: string | null; is_active: boolean;
}
export interface CaddySnapshotDetail extends CaddySnapshot { content: string; validation_output: string; diff_from_parent: string | null }
export interface ManagedCertificate { subjects: string[]; issuer: string; issuer_kind: 'acme' | 'internal' | 'other'; not_before: string; not_after: string; serial_hex: string; storage_path: string }
export interface ProxyRoute {
  id: number; domain: string; path_matcher: string; upstream: string; source_container: string | null; tls_mode: 'auto' | 'internal' | 'off';
  enable_compression: boolean; websocket_friendly: boolean; enabled: boolean; sort_order: number; note: string; created_at: string; updated_at: string; pending_apply?: boolean;
}
export interface UpstreamSuggestion { container: string; state: string; image: string; container_port: number; upstream: string; already_routed: boolean }
export interface RoutesPreview { base_sha256: string; caddyfile: string; diff: string; changed: boolean }

export type HeartbeatStatus = 'new' | 'up' | 'late' | 'down' | 'failed' | 'paused';
export interface Heartbeat {
  id: number; uuid: string; name: string; description: string; interval_seconds: number; grace_seconds: number; max_runtime_seconds: number | null;
  status: HeartbeatStatus; last_ping_at: string | null; last_success_at: string | null; last_start_at: string | null; last_exit_code: number | null;
  next_due_at: string | null; tags: string[]; ping_url: string; examples: { curl: string; cron: string; systemd: string; exit_code: string };
}
export interface HeartbeatPing { id: number; received_at: string; kind: 'success' | 'fail' | 'start' | 'log'; exit_code: number | null; duration_ms: number | null; payload: string | null; payload_truncated: boolean; source_ip: string | null; user_agent: string | null }

export type TlsStatus = 'unknown' | 'ok' | 'warning' | 'critical' | 'expired' | 'invalid' | 'unreachable';
export interface TlsEndpoint {
  id: number; name: string; host: string; port: number; sni: string; protocol: string; verify_chain: boolean; warn_days: number[];
  check_interval_seconds: number; timeout_ms: number; enabled: boolean; last_checked_at: string | null; next_check_at: string | null;
  last_status: TlsStatus; last_not_after: string | null; last_error: string | null; days_left: number | null; has_custom_ca: boolean;
}
export interface TlsCheck {
  checked_at: string; reachable: boolean; chain_valid: boolean | null; hostname_matches: boolean | null; error: string | null; latency_ms: number | null;
  tls_version: string | null; subject: string | null; issuer: string | null; san: string[] | null; serial_hex: string | null; fingerprint_sha256: string | null;
  not_before: string | null; not_after: string | null;
}
export interface TlsDetail extends TlsEndpoint { checks: TlsCheck[] }

export type DriftStatus = 'unknown' | 'in_sync' | 'drifted' | 'missing' | 'not_allowed' | 'error';
export interface DriftWatch {
  id: number; path: string; label: string; enabled: boolean; check_interval_seconds: number; store_content: boolean; max_content_bytes: number;
  baseline_sha256: string | null; baseline_set_at: string | null; last_sha256: string | null; last_status: DriftStatus; last_error: string | null;
  last_checked_at: string | null; last_changed_at: string | null; next_check_at: string | null;
}
export interface DriftRevision { id: number; observed_at: string; sha256: string | null; size_bytes: number | null; mode: number | null; uid: number | null; gid: number | null; selinux_context: string | null; content_state: string; is_baseline: boolean }
export interface DriftRevisionDetail { id: number; observed_at: string; sha256: string | null; content_state: string; content: string | null; diff_from_previous: string | null }

export interface FileDrop {
  id: number; slug: string; url: string; original_name: string; content_type: string; size_bytes: number; sha256: string; has_password: boolean;
  uploaded_by_name: string; created_at: string; expires_at: string; max_downloads: number | null; download_count: number; last_downloaded_at: string | null;
  deleted_at: string | null; delete_reason: string | null;
}

export interface RelaySource { id: number; slug: string; name: string; token_prefix: string; enabled: boolean; created_at: string; last_received_at: string | null; url?: string }
export interface RelaySourceCreated extends RelaySource { token: string; url: string; example: string }
export type TargetKind = 'teams' | 'mattermost' | 'matrix' | 'smtp' | 'generic_webhook';
export interface RelayTarget { id: number; name: string; kind: TargetKind; config: Record<string, unknown> | string; has_secret: boolean; enabled: boolean; created_at: string; updated_at: string }
export interface RelayRoute { id: number; source_id: number; source_name: string; target_id: number; target_name: string; event_type_pattern: string; enabled: boolean }
export interface RelayEvent { id: number; origin: 'inbound' | 'alert' | 'system'; source_id: number | null; source_name: string | null; event_type: string; received_at: string; deliveries: number; delivered: number; pending: number; failed: number; dead: number }
export interface DeliveryAttempt { attempted_at: string; duration_ms: number; http_status: number | null; error: string | null; response_excerpt: string | null }
export interface Delivery { id: number; target_id: number; target_name: string | null; target_kind: string | null; status: 'pending' | 'in_flight' | 'delivered' | 'failed' | 'dead'; attempt_count: number; max_attempts: number; next_attempt_at: string; last_attempt_at: string | null; last_http_status: number | null; last_error: string | null; delivered_at: string | null; attempts: DeliveryAttempt[] }
export interface RelayEventDetail { id: number; origin: string; source_id: number | null; event_type: string; idempotency_key: string | null; payload: unknown; received_at: string; deliveries: Delivery[] }

export interface AuditEntry {
  id: number; occurred_at: string; actor_user_id: number | null; actor_name: string; actor_kind: 'user' | 'api_token' | 'system'; source_ip: string | null;
  action: string; target_type: string | null; target_id: string | null; outcome: 'success' | 'failure' | 'denied';
  before_state: unknown; after_state: unknown; diff: string | null; metadata: unknown; prev_hash: string | null; entry_hash: string;
}
export interface AuditVerify { entries_checked: number; intact: boolean; first_broken_id: number | null }

export interface User { id: number; username: string; display_name: string; email: string | null; role: Role; is_disabled: boolean; must_change_password: boolean; locked_until: string | null; last_login_at: string | null; created_at: string; updated_at: string }
export interface ApiToken { id: number; user_id: number; username: string; name: string; token_prefix: string; scopes: string[]; created_at: string; expires_at: string | null; last_used_at: string | null; last_used_ip: string | null; revoked_at: string | null }
export interface AuthSession { id: string; auth_method: string; ip: string | null; user_agent: string | null; created_at: string; last_seen_at: string; expires_at: string; current: boolean }
