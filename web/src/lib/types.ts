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
