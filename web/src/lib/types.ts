export interface Me {
  id: number;
  username: string;
  full_name: string;
  job_title: string;
  phone: string;
  /** 0 = no photo; changes whenever the photo does. */
  avatar_version: number;
  email: string;
  role_id: number;
  role: string;
  /** Permission ids granted by the role; "*" means everything. */
  permissions: string[];
  must_change_password: boolean;
  /** Older accounts signed in with a username and must add an email first. */
  email_required: boolean;
  two_factor_required: boolean;
  totp_enabled: boolean;
}

export interface OsInfo {
  id: string;
  version_id: string;
  pretty_name: string;
  family: "debian" | "rhel" | "unknown";
  supported: boolean;
  arch: string;
}

export interface SystemInfo {
  hostname: string;
  os: OsInfo;
  kernel: string;
  uptime_secs: number;
  load_avg: [number, number, number];
  cpu_count: number;
  cpu_usage: number;
  mem_total: number;
  mem_used: number;
  swap_total: number;
  swap_used: number;
  disk_total: number;
  disk_used: number;
  panel_version: string;
}

export type JobStatus = "queued" | "running" | "success" | "failed" | "interrupted";

export interface Job {
  id: string;
  kind: string;
  title: string;
  status: JobStatus;
  progress: number;
  step: string | null;
  error: string | null;
  created_at: number;
  started_at: number | null;
  finished_at: number | null;
}

export interface LogLine {
  seq: number;
  ts: number;
  stream: "out" | "err" | "info";
  line: string;
}

export type JobEvent =
  | ({ type: "log" } & LogLine)
  | { type: "progress"; progress: number; step: string | null }
  | { type: "status"; status: JobStatus; error: string | null };

export interface VersionInfo {
  id: string;
  status: string;
  lts: boolean;
  eol: string | null;
  latest: string | null;
  available: boolean;
  recommended: boolean;
}

export interface ServiceInfo {
  active_state: string;
  sub_state: string;
  enabled: string;
  main_pid: number;
  memory_bytes: number | null;
}

export interface ServerStats {
  version: string;
  version_comment: string;
  datadir: string;
  port: number;
  bind_address: string;
  socket: string;
  server_id: number;
  log_bin: boolean;
  gtid_current_pos: string;
  wsrep_on: boolean;
  wsrep_cluster_name: string;
  wsrep_node_name: string;
  buffer_pool_size: number;
  max_connections: number;
  charset: string;
  collation: string;
  uptime: number;
  threads_connected: number;
  threads_running: number;
  questions: number;
  max_used_connections: number;
  slow_queries: number;
  databases: number;
  data_size: number;
}

export interface MariaDbStatus {
  installed: boolean;
  version: string | null;
  managed: boolean;
  galera_installed: boolean;
  config_path: string;
  service: ServiceInfo;
  server: ServerStats | null;
  sql_error: string | null;
  active_job: string | null;
  pending_restart: string[];
}

export interface DbSample {
  qps: number;
  tps: number;
  select_ps: number;
  insert_ps: number;
  update_ps: number;
  delete_ps: number;
  threads_connected: number;
  threads_running: number;
  conn_ps: number;
  aborted_ps: number;
  bytes_in_ps: number;
  bytes_out_ps: number;
  rows_read_ps: number;
  rows_inserted_ps: number;
  rows_updated_ps: number;
  rows_deleted_ps: number;
  innodb_reads_ps: number;
  innodb_writes_ps: number;
  bp_hit: number;
  bp_used_pct: number;
  bp_dirty_pct: number;
  slow_ps: number;
  tmp_disk_ps: number;
  lock_waits_ps: number;
}

export interface MetricSample {
  ts: number;
  cpu: number;
  mem_used: number;
  mem_total: number;
  load1: number;
  disk_r_iops: number;
  disk_w_iops: number;
  disk_r_bps: number;
  disk_w_bps: number;
  net_rx_bps: number;
  net_tx_bps: number;
  db?: DbSample;
}

export interface MetricSeries {
  step: number;
  points: MetricSample[];
}

export interface Process {
  id: number;
  user: string;
  host: string;
  db: string | null;
  command: string;
  time: number;
  time_ms: number;
  state: string | null;
  info: string | null;
  memory_used: number;
  examined_rows: number;
  internal: boolean;
}

export interface SlowSettings {
  enabled: boolean;
  long_query_time: number;
  log_queries_not_using_indexes: boolean;
  file: string;
  file_size: number;
}

export interface SlowGroup {
  fingerprint: string;
  count: number;
  total_time: number;
  avg_time: number;
  max_time: number;
  avg_rows_examined: number;
  avg_rows_sent: number;
  last_seen: string | null;
  sample: string;
  db: string | null;
}

export interface SlowReport {
  settings: SlowSettings;
  total_entries: number;
  truncated: boolean;
  groups: SlowGroup[];
}

export interface VarInfo {
  name: string;
  value: string | null;
  default: string | null;
  origin: string;
  scope: string;
  vtype: string;
  comment: string;
  min: string | null;
  max: string | null;
  block_size: string | null;
  options: string[] | null;
  dynamic: boolean;
  editable: boolean;
  source_path: string | null;
  category: string;
  pending: string | null;
}

export interface ChangeResult {
  name: string;
  ok: boolean;
  applied_live: boolean;
  restart_required: boolean;
  persisted: boolean;
  error: string | null;
}

export interface ConfFile {
  path: string;
  target: string | null;
  size: number;
  modified: number;
  managed: boolean;
}

export interface HistoryEntry {
  id: number;
  ts: number;
  user_id: number | null;
  path: string;
  note: string | null;
  content_before?: string;
  content_after?: string;
}

export interface Recommendation {
  name: string;
  current: string;
  suggested: string;
  reason: string;
  severity: "info" | "warning" | "critical";
}

export interface Database {
  name: string;
  charset: string;
  collation: string;
  tables: number;
  views: number;
  rows: number;
  data_bytes: number;
  index_bytes: number;
  free_bytes: number;
  system: boolean;
}

export interface Collation {
  name: string;
  charset: string;
  is_default: boolean;
}

export interface Charsets {
  charsets: string[];
  collations: Collation[];
  server_charset: string;
  server_collation: string;
  engines: string[];
}

export interface DbTable {
  name: string;
  kind: "table" | "view";
  engine: string | null;
  rows: number;
  data_bytes: number;
  index_bytes: number;
  free_bytes: number;
  collation: string | null;
  row_format: string | null;
  auto_increment: number | null;
  has_primary_key: boolean;
  created: string | null;
  updated: string | null;
  comment: string | null;
}

export interface Limits {
  max_user_connections: number;
  max_connections_per_hour: number;
  max_queries_per_hour: number;
  max_updates_per_hour: number;
}

export interface Grant {
  database: string;
  privileges: string[];
  grant_option: boolean;
}

export interface Account {
  user: string;
  host: string;
  plugin: string;
  locked: boolean;
  password_expired: boolean;
  require_ssl: boolean;
  is_role: boolean;
  protected: boolean;
  limits: Limits;
  grants: Grant[];
  other_grants: string[];
}

export type FwAction = "allow" | "deny" | "reject" | "limit";
export type FwProto = "tcp" | "udp" | "any";

export interface FwRule {
  id: string;
  action: FwAction;
  proto: FwProto;
  port: string | null;
  source: string | null;
  comment: string | null;
  service: string | null;
  v4: boolean;
  v6: boolean;
  protects: string | null;
}

export interface FwStatus {
  backend: "ufw" | "firewalld";
  installed: boolean;
  enabled: boolean;
  default_incoming_allow: boolean;
  zone: string | null;
  rules_with_ids: FwRule[];
  protected: { port: number; label: string }[];
  pending: { token: string; description: string; seconds_left: number } | null;
  client_ip: string | null;
}

export interface FwChange {
  needs_confirmation: boolean;
  token: string | null;
  seconds: number;
}

export interface FwMariaDb {
  port: number;
  open_to_anyone: boolean;
  rules: FwRule[];
  hosts: { user: string; host: string; cidr: string | null; allowed: boolean }[];
}

export type BackupKind = "physical" | "logical" | "binlog";

export interface KeyStatus {
  configured: boolean;
  key_id: string | null;
  recipient: string | null;
  server_id: string;
}

export interface Destination {
  id: number;
  name: string;
  endpoint: string;
  region: string;
  bucket: string;
  prefix: string;
  access_key: string;
  path_style: boolean;
  created_at: number;
}

export interface Schedule {
  id: number;
  name: string;
  kind: BackupKind;
  destination_id: number;
  cron: string;
  databases: string | null;
  databases_list: string[] | null;
  keep_count: number;
  keep_days: number;
  enabled: boolean;
  last_run_at: number | null;
  created_at: number;
  next_run_at: number | null;
}

export interface BackupRow {
  id: string;
  schedule_id: number | null;
  destination_id: number;
  kind: BackupKind;
  status: "running" | "success" | "failed";
  started_at: number;
  finished_at: number | null;
  size_bytes: number;
  object_prefix: string;
  error: string | null;
  job_id: string | null;
  databases: string | null;
}

export interface BinlogSummary {
  destination_id: number;
  files: number;
  size_bytes: number;
  first_ts: number | null;
  last_ts: number | null;
  last_upload: number | null;
}

export interface RestoreServer {
  server_id: string;
  hostname: string;
  key_id: string;
  updated_at: number;
  this_server: boolean;
}

export interface ManifestObject {
  key: string;
  role: "mbstream" | "database" | "users";
  database?: string;
  raw_bytes: number;
  stored_bytes: number;
  sha256: string;
}

export interface Manifest {
  id: string;
  kind: BackupKind;
  server_id: string;
  hostname: string;
  mariadb_version: string;
  key_id: string;
  started_at: number;
  finished_at: number;
  databases: string[];
  binlog: { file: string; position: number; gtid: string } | null;
  objects: ManifestObject[];
}

export interface RestoreCatalog {
  server: RestoreServer;
  key_matches: boolean;
  backups: Manifest[];
  binlogs: { name: string; key: string; end_ts: number; size: number }[];
  pitr_until: number | null;
  installed_version: string | null;
}
