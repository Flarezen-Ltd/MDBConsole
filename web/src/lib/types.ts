export interface Me {
  id: number;
  username: string;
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
}
