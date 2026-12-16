export interface UploadInfo {
  id: string;
  filename: string;
  size: number;
  received: number;
  status: "uploading" | "ready" | "deleted";
  scan: FileScan | null;
  created_at: number;
}

export interface FileScan {
  format: string;
  size: number;
  uncompressed: number;
  statements: number;
  tool: string | null;
  server_version: string | null;
  databases: string[];
  dropped: Record<string, number>;
  version_comments_removed: number;
  collations: Record<string, number>;
  definers: string[];
  warnings: Record<string, number>;
  violations: string[];
}

export interface ImportRow {
  id: string;
  kind: "file" | "remote";
  title: string;
  status: "running" | "success" | "failed" | "cancelled";
  error: string | null;
  created_at: number;
  finished_at: number | null;
  job_id: string | null;
}

export interface ImportOverview {
  uploads: UploadInfo[];
  imports: ImportRow[];
  running_job: string | null;
  max_file_bytes: number;
  chunk_bytes: number;
  this_server_ip: string;
}

export interface DbSummary {
  database: string;
  tables?: number;
  rows?: number;
  bytes?: number;
  views?: number;
  routines?: number;
  triggers?: number;
  error?: string;
}

export interface ImportResult {
  kind: "file" | "remote";
  elapsed_secs: number;
  databases: DbSummary[];
  fixes: { collations: Record<string, number>; version_comments_removed: number; definers_rewritten: number; dropped: Record<string, number> };
  warnings: Record<string, number>;
  definer_fallback: { account: string; message: string } | null;
  users?: { user: string; host: string; status: string; note: string }[];
  verification?: { checked: number; matching: number; differing: number; skipped: number; rows?: { database: string; table: string; source_rows: number; local_rows: number; status: string }[] } | { database: string; table: string; source_rows: number; local_rows: number; status: string }[];
  error_count: number;
  errors?: string[];
  [k: string]: unknown;
}

export interface ImportDetail extends ImportRow {
  options: Record<string, unknown> | null;
  result: ImportResult | null;
  upload_id: string | null;
}

export interface RemoteDbInfo {
  name: string;
  charset: string;
  collation: string;
  tables: number;
  rows: number;
  bytes: number;
  views: number;
  routines: number;
  triggers: number;
  events: number;
  engines: Record<string, number>;
  no_primary_key: number;
}

export interface RemoteScan {
  server: { version: string; flavor: string; comment: string; binlog: boolean; current_user: string };
  databases: RemoteDbInfo[];
  users: { user: string; host: string; plugin: string; portable: boolean }[];
  findings: { level: "info" | "warn" | "error"; text: string }[];
  privileges_ok: boolean;
  total_bytes: number;
  this_server_ip: string;
}
