"use client";

import { useRef, useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { toast } from "sonner";
import { FileUp, Loader2, Search, Trash2, Upload } from "lucide-react";
import { api, ApiError } from "@/lib/api";
import type { Job } from "@/lib/types";
import { formatBytes } from "@/lib/format";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { NativeSelect } from "@/components/ui/native-select";
import { Switch } from "@/components/ui/switch";
import { Field, Note, errMsg } from "./shared";
import type { FileScan, ImportOverview, UploadInfo } from "./types";

const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms));

async function waitJob(id: string): Promise<Job> {
  for (;;) {
    const j = await api.get<Job>(`/jobs/${id}`);
    if (j.status !== "running" && j.status !== "queued") return j;
    await sleep(1500);
  }
}

function Toggle({ checked, onChange, children, hint }: { checked: boolean; onChange: (v: boolean) => void; children: React.ReactNode; hint?: string }) {
  return (
    <label className="flex items-start gap-2 text-[13px]">
      <Switch size="sm" checked={checked} onCheckedChange={onChange} className="mt-0.5" />
      <span>
        {children}
        {hint && <span className="block text-xs text-muted-foreground">{hint}</span>}
      </span>
    </label>
  );
}

export function FileImport({ overview, onStarted }: { overview: ImportOverview; onStarted: (importId: string, jobId: string) => void }) {
  const qc = useQueryClient();
  const inputRef = useRef<HTMLInputElement>(null);
  const [upload, setUpload] = useState<UploadInfo | null>(null);
  const [sent, setSent] = useState(0);
  const [uploading, setUploading] = useState(false);
  const [scanning, setScanning] = useState(false);

  const [mode, setMode] = useState<"single" | "multi">("single");
  const [target, setTarget] = useState("");
  const [createTarget, setCreateTarget] = useState(true);
  const [allowExisting, setAllowExisting] = useState(false);
  const [maps, setMaps] = useState<Record<string, string>>({});
  const [ifExists, setIfExists] = useState<"fail" | "replace">("fail");
  const [fixCollations, setFixCollations] = useState(true);
  const [definer, setDefiner] = useState("auto");
  const [dropAccounts, setDropAccounts] = useState(true);
  const [continueOnError, setContinueOnError] = useState(false);
  const [batchCommit, setBatchCommit] = useState(true);
  const [writeBinlog, setWriteBinlog] = useState(true);
  const [confirm, setConfirm] = useState("");

  const { data: inbox } = useQuery({ queryKey: ["imports-inbox"], queryFn: () => api.get<{ dir: string; files: { name: string; size: number; modified: number }[] }>("/imports/inbox"), refetchInterval: 15_000 });
  async function pickServerFile(name: string) {
    try {
      const up = await api.post<UploadInfo>("/imports/inbox/use", { name });
      setUpload(up);
      refresh();
      await runScan(up.id);
    } catch (e) {
      toast.error(errMsg(e));
    }
  }

  const refresh = () => qc.invalidateQueries({ queryKey: ["imports"] });
  const scan: FileScan | null = upload?.scan ?? null;
  const blocked = (scan?.violations.length ?? 0) > 0;

  async function pickFile(file: File) {
    if (file.size > overview.max_file_bytes) return toast.error(`The file is larger than ${formatBytes(overview.max_file_bytes)}`);
    setUploading(true);
    try {
      // creating again with the same name and size resumes an interrupted upload
      let up = await api.post<UploadInfo>("/imports/uploads", { filename: file.name, size: file.size });
      setUpload(up);
      let offset = up.received;
      setSent(offset);
      while (offset < file.size) {
        const end = Math.min(offset + overview.chunk_bytes, file.size);
        const body = await file.slice(offset, end).arrayBuffer();
        const res = await fetch(`/api/imports/uploads/${up.id}/chunk?offset=${offset}`, {
          method: "POST",
          credentials: "same-origin",
          headers: { "x-mdbp-csrf": "1", "content-type": "application/octet-stream" },
          body,
        });
        if (!res.ok) {
          const t = await res.text();
          let msg = t;
          try {
            msg = JSON.parse(t).error ?? t;
          } catch {}
          throw new Error(msg);
        }
        const j = (await res.json()) as { received: number };
        offset = j.received;
        setSent(offset);
      }
      up = await api.get<UploadInfo>(`/imports/uploads/${up.id}`);
      setUpload(up);
      refresh();
      await runScan(up.id);
    } catch (e) {
      toast.error(e instanceof Error ? e.message : "Upload failed — pick the same file again to resume");
    } finally {
      setUploading(false);
      if (inputRef.current) inputRef.current.value = "";
    }
  }

  async function runScan(id: string) {
    setScanning(true);
    try {
      const { job_id } = await api.post<{ job_id: string }>(`/imports/uploads/${id}/scan`);
      const j = await waitJob(job_id);
      if (j.status !== "success") toast.error(j.error ?? "The scan failed");
      const up = await api.get<UploadInfo>(`/imports/uploads/${id}`);
      setUpload(up);
      if (up.scan) {
        setMaps(Object.fromEntries(up.scan.databases.map((d) => [d, d])));
        setMode(up.scan.databases.length > 1 ? "multi" : "single");
      }
      refresh();
    } catch (e) {
      toast.error(errMsg(e, "The scan failed"));
    } finally {
      setScanning(false);
    }
  }

  const del = useMutation({
    mutationFn: (id: string) => api.del(`/imports/uploads/${id}`),
    onSuccess: (_d, id) => {
      if (upload?.id === id) setUpload(null);
      refresh();
    },
    onError: (e) => toast.error(errMsg(e)),
  });

  const start = useMutation({
    mutationFn: () =>
      api.post<{ import_id: string; job_id: string }>("/imports/file", {
        upload_id: upload!.id,
        mode,
        target: target.trim(),
        create_target: createTarget,
        allow_existing: allowExisting,
        databases: mode === "multi" ? Object.entries(maps).map(([source, t]) => ({ source, target: t.trim() })) : [],
        if_exists: ifExists,
        fix_collations: fixCollations,
        definer,
        drop_account_statements: dropAccounts,
        continue_on_error: continueOnError,
        batch_commit: batchCommit,
        write_binlog: writeBinlog,
        confirm,
      }),
    onSuccess: (r) => onStarted(r.import_id, r.job_id),
    onError: (e) => toast.error(e instanceof ApiError ? e.message : "Could not start the import"),
  });

  const ready = upload?.status === "ready" && scan;
  const resumable = overview.uploads.filter((u) => u.id !== upload?.id);
  const valid = mode === "single" ? target.trim().length > 0 : Object.values(maps).every((t) => t.trim()) && Object.keys(maps).length > 0;

  return (
    <div className="space-y-5">
      <div className="space-y-3 rounded-lg border p-4">
        <div className="flex items-center gap-2 text-sm font-medium">
          <FileUp className="size-4" /> 1. Upload the SQL file
        </div>
        <p className="text-xs text-muted-foreground">
          A <code>mysqldump</code> / <code>mariadb-dump</code> / phpMyAdmin export. <code>.sql</code>, <code>.sql.gz</code> and <code>.sql.zst</code> are accepted, up to {formatBytes(overview.max_file_bytes)}. Big files are sent in pieces and an interrupted upload
          can be resumed by choosing the same file again.
        </p>
        <input ref={inputRef} type="file" accept=".sql,.gz,.zst,.txt" className="hidden" onChange={(e) => e.target.files?.[0] && pickFile(e.target.files[0])} />
        <div className="flex flex-wrap items-center gap-2">
          <Button onClick={() => inputRef.current?.click()} disabled={uploading || scanning}>
            {uploading ? <Loader2 className="size-4 animate-spin" /> : <Upload className="size-4" />} Choose file
          </Button>
          {upload && (
            <span className="text-[13px] text-muted-foreground">
              {upload.filename} · {formatBytes(upload.size)}
            </span>
          )}
        </div>
        {uploading && upload && (
          <div className="space-y-1">
            <div className="h-1.5 overflow-hidden rounded-full bg-muted">
              <div className="h-full bg-primary transition-all" style={{ width: `${Math.round((sent / Math.max(upload.size, 1)) * 100)}%` }} />
            </div>
            <p className="text-xs text-muted-foreground">
              {formatBytes(sent)} of {formatBytes(upload.size)}
            </p>
          </div>
        )}
        {!upload && inbox && (
          <div className="space-y-1.5 border-t pt-3">
            <div className="text-xs font-medium text-muted-foreground">Or use a file already on this server (best for very large dumps)</div>
            <p className="text-xs text-muted-foreground">
              Copy it into <code>{inbox.dir}</code> (for example with <code>scp</code> or <code>rsync</code>); it is read in place and never deleted.
            </p>
            {inbox.files.length === 0 && <p className="text-xs text-muted-foreground">No files there yet.</p>}
            {inbox.files.map((f) => (
              <div key={f.name} className="flex items-center gap-2 rounded-md border px-3 py-2 text-[13px]">
                <span className="min-w-0 flex-1 truncate">
                  {f.name} <span className="text-muted-foreground">· {formatBytes(f.size)}</span>
                </span>
                <Button size="sm" variant="outline" disabled={scanning} onClick={() => pickServerFile(f.name)}>
                  Use
                </Button>
              </div>
            ))}
          </div>
        )}
        {resumable.length > 0 && !upload && (
          <div className="space-y-1.5 pt-1">
            <div className="text-xs font-medium text-muted-foreground">Already on this server</div>
            {resumable.map((u) => (
              <div key={u.id} className="flex items-center gap-2 rounded-md border px-3 py-2 text-[13px]">
                <span className="min-w-0 flex-1 truncate">
                  {u.filename} <span className="text-muted-foreground">· {formatBytes(u.size)}{u.status === "uploading" ? ` · ${Math.round((u.received / Math.max(u.size, 1)) * 100)}% uploaded (choose the same file to resume)` : ""}</span>
                </span>
                {u.status === "ready" && (
                  <Button
                    size="sm"
                    variant="outline"
                    onClick={() => {
                      setUpload(u);
                      if (u.scan) {
                        setMaps(Object.fromEntries(u.scan.databases.map((d) => [d, d])));
                        setMode(u.scan.databases.length > 1 ? "multi" : "single");
                      }
                    }}
                  >
                    Use
                  </Button>
                )}
                <Button size="icon-sm" variant="ghost" aria-label="Delete upload" onClick={() => del.mutate(u.id)}>
                  <Trash2 className="size-4" />
                </Button>
              </div>
            ))}
          </div>
        )}
      </div>

      {upload?.status === "ready" && !scan && !scanning && (
        <Button variant="outline" onClick={() => runScan(upload.id)}>
          <Search className="size-4" /> Scan the file
        </Button>
      )}
      {scanning && (
        <p className="flex items-center gap-2 text-[13px] text-muted-foreground">
          <Loader2 className="size-4 animate-spin" /> Reading through the file…
        </p>
      )}

      {ready && scan && (
        <>
          <div className="space-y-3 rounded-lg border p-4">
            <div className="text-sm font-medium">2. What is in the file</div>
            <dl className="grid gap-x-6 gap-y-1 text-[13px] sm:grid-cols-2">
              <div>Created by: <span className="text-muted-foreground">{scan.tool ?? "unknown tool"}{scan.server_version ? ` (server ${scan.server_version})` : ""}</span></div>
              <div>Format: <span className="text-muted-foreground">{scan.format} · {formatBytes(scan.uncompressed)} of SQL</span></div>
              <div>Statements: <span className="text-muted-foreground">{scan.statements.toLocaleString()}</span></div>
              <div>Databases named: <span className="text-muted-foreground">{scan.databases.join(", ") || "none (a plain table dump)"}</span></div>
            </dl>
            {blocked && (
              <Note level="error">
                This file cannot be imported because it contains things that are not allowed:
                {scan.violations.map((v) => (
                  <span key={v} className="block">• {v}</span>
                ))}
              </Note>
            )}
            {Object.keys(scan.collations).length > 0 && <Note>MySQL 8 collations found ({Object.keys(scan.collations).join(", ")}). They are mapped to MariaDB equivalents.</Note>}
            {scan.definers.length > 0 && <Note>Views / routines / triggers owned by: {scan.definers.join(", ")}.</Note>}
            {Object.keys(scan.dropped).length > 0 && <Note>Will be left out: {Object.entries(scan.dropped).map(([k, n]) => `${n} ${k}`).join(", ")}.</Note>}
          </div>

          {!blocked && (
            <div className="space-y-4 rounded-lg border p-4">
              <div className="text-sm font-medium">3. Where to put it</div>
              {scan.databases.length > 1 && (
                <Field label="Layout">
                  <NativeSelect value={mode} onChange={(e) => setMode(e.target.value as "single" | "multi")}>
                    <option value="multi">Keep the file&apos;s databases (rename if you like)</option>
                    <option value="single">Everything into one database</option>
                  </NativeSelect>
                </Field>
              )}
              {mode === "single" ? (
                <>
                  <Field label="Database name" hint="Letters, digits, _ and $ only.">
                    <Input value={target} onChange={(e) => setTarget(e.target.value)} placeholder="my_database" />
                  </Field>
                  <Toggle checked={createTarget} onChange={setCreateTarget}>Create it if it does not exist</Toggle>
                  <Toggle checked={allowExisting} onChange={setAllowExisting} hint="Without this an existing database is never touched.">Load into the database even if it already exists</Toggle>
                </>
              ) : (
                <>
                  <div className="space-y-2">
                    {scan.databases.map((d) => (
                      <div key={d} className="flex items-center gap-2 text-[13px]">
                        <span className="w-40 shrink-0 truncate font-mono">{d}</span>
                        <span className="text-muted-foreground">→</span>
                        <Input value={maps[d] ?? d} onChange={(e) => setMaps({ ...maps, [d]: e.target.value })} className="max-w-xs" />
                      </div>
                    ))}
                  </div>
                  <Field label="If a database with that name already exists">
                    <NativeSelect value={ifExists} onChange={(e) => setIfExists(e.target.value as "fail" | "replace")}>
                      <option value="fail">Stop — do not touch it</option>
                      <option value="replace">Replace it (its current data is dropped)</option>
                    </NativeSelect>
                  </Field>
                </>
              )}
            </div>
          )}

          {!blocked && (
            <div className="space-y-3 rounded-lg border p-4">
              <div className="text-sm font-medium">4. Options</div>
              <Toggle checked={fixCollations} onChange={setFixCollations} hint="utf8mb4_0900_* does not exist in MariaDB.">Convert MySQL 8 collations</Toggle>
              <Field label="Views, routines and triggers owner (DEFINER)">
                <NativeSelect value={definer} onChange={(e) => setDefiner(e.target.value)}>
                  <option value="auto">Keep owners that exist here, replace the others (recommended)</option>
                  <option value="strip">Remove the owner (runs as whoever loads it)</option>
                  <option value="keep">Keep as in the file (fails if the account is missing)</option>
                </NativeSelect>
              </Field>
              <Toggle checked={dropAccounts} onChange={setDropAccounts} hint="GRANT / CREATE USER lines in the file are ignored. Safer: a dump file cannot create accounts.">Skip account statements</Toggle>
              <Toggle checked={batchCommit} onChange={setBatchCommit} hint="Much faster, especially on Galera.">Group inserts into large transactions</Toggle>
              <Toggle checked={writeBinlog} onChange={setWriteBinlog} hint="Turn off only if replicas should not receive this data.">Write to the binary log (replicate to other nodes)</Toggle>
              <Toggle checked={continueOnError} onChange={setContinueOnError} hint="Otherwise the import stops at the first error and reports its line.">Keep going after an error</Toggle>
            </div>
          )}

          {!blocked && (
            <div className="flex flex-wrap items-end gap-3">
              <Field label='Type "import" to start'>
                <Input value={confirm} onChange={(e) => setConfirm(e.target.value)} className="w-48" />
              </Field>
              <Button disabled={confirm !== "import" || !valid || start.isPending} onClick={() => start.mutate()}>
                {start.isPending && <Loader2 className="size-4 animate-spin" />} Start import
              </Button>
            </div>
          )}
        </>
      )}
    </div>
  );
}
