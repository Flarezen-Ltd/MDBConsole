"use client";

import Link from "next/link";
import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { toast } from "sonner";
import { AlertTriangle, ArrowLeft, Check, CheckCircle2, Clock, HardDrive, KeyRound, Loader2, RotateCcw, ScrollText, Search, Server } from "lucide-react";
import { api, ApiError } from "@/lib/api";
import type { Job, KeyStatus, Manifest, RestoreCatalog, RestoreServer } from "@/lib/types";
import { formatBytes, formatTime, timeAgo } from "@/lib/format";
import { cn } from "@/lib/utils";
import { PageHeader } from "@/components/panel/page-header";
import { JobConsole } from "@/components/panel/job-console";
import { useDestinations } from "@/components/backups/destinations";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { NativeSelect } from "@/components/ui/native-select";
import { Skeleton } from "@/components/ui/skeleton";
import { Switch } from "@/components/ui/switch";

const STEPS = ["Source", "Recovery key", "Restore point", "Confirm"];

function Stepper({ step }: { step: number }) {
  return (
    <ol className="mb-5 flex flex-wrap items-center gap-2 text-xs">
      {STEPS.map((s, i) => (
        <li key={s} className="flex items-center gap-2">
          <span
            className={cn(
              "grid size-6 place-items-center rounded-full border text-[11px] font-semibold",
              i < step && "border-primary bg-primary text-primary-foreground",
              i === step && "border-primary text-primary",
              i > step && "text-muted-foreground",
            )}
          >
            {i < step ? <Check className="size-3.5" /> : i + 1}
          </span>
          <span className={cn(i === step ? "font-medium" : "text-muted-foreground")}>{s}</span>
          {i < STEPS.length - 1 && <span className="mx-1 h-px w-6 bg-border" />}
        </li>
      ))}
    </ol>
  );
}

/** unix seconds <-> <input type="datetime-local"> in browser local time. */
const toLocalInput = (ts: number) => {
  const d = new Date(ts * 1000);
  const p = (n: number) => String(n).padStart(2, "0");
  return `${d.getFullYear()}-${p(d.getMonth() + 1)}-${p(d.getDate())}T${p(d.getHours())}:${p(d.getMinutes())}:${p(d.getSeconds())}`;
};
const fromLocalInput = (v: string) => Math.floor(new Date(v).getTime() / 1000);
const majorMinor = (v: string) => v.split(/[.-]/).slice(0, 2).join(".");

function BackupCard({ m, selected, onSelect, installed }: { m: Manifest; selected: boolean; onSelect: () => void; installed: string | null }) {
  const size = m.objects.reduce((s, o) => s + o.stored_bytes, 0);
  const physical = m.kind === "physical";
  const compat = !physical ? "Any MariaDB version" : !installed ? `Will install MariaDB ${majorMinor(m.mariadb_version)}` : majorMinor(installed) === majorMinor(m.mariadb_version) ? `MariaDB ${majorMinor(m.mariadb_version)} ✓` : `Needs ${majorMinor(m.mariadb_version)} (have ${majorMinor(installed)})`;
  const incompatible = physical && !!installed && majorMinor(installed) !== majorMinor(m.mariadb_version);
  return (
    <button
      type="button"
      disabled={incompatible}
      onClick={onSelect}
      className={cn(
        "flex w-full items-center gap-3 rounded-md border p-3 text-left transition-colors",
        selected ? "border-primary bg-primary/[0.05] ring-1 ring-primary" : "hover:bg-muted/40",
        incompatible && "cursor-not-allowed opacity-50",
      )}
    >
      <span className={cn("grid size-9 shrink-0 place-items-center rounded-md", physical ? "bg-primary/10 text-primary" : "bg-sky-500/10 text-sky-600 dark:text-sky-400")}>
        {physical ? <HardDrive className="size-4" /> : <ScrollText className="size-4" />}
      </span>
      <span className="min-w-0 flex-1">
        <span className="block text-[13px] font-medium">
          {formatTime(m.started_at)} <span className="font-normal text-muted-foreground">· {timeAgo(m.started_at)}</span>
        </span>
        <span className="block truncate text-xs text-muted-foreground">
          {physical ? "Full physical" : "SQL dump"} · {formatBytes(size)} · {m.databases.join(", ") || "no user databases"}
        </span>
      </span>
      <span className={cn("hidden shrink-0 text-xs sm:block", incompatible ? "text-destructive" : "text-muted-foreground")}>{compat}</span>
    </button>
  );
}

function RunningRestore({ jobId, onDone }: { jobId: string; onDone: () => void }) {
  const { data: job } = useQuery({
    queryKey: ["job", jobId],
    queryFn: () => api.get<Job>(`/jobs/${jobId}`),
    refetchInterval: (q) => (q.state.data?.status === "running" ? 3_000 : false),
  });
  if (!job) return <Skeleton className="h-96 rounded-lg" />;
  return (
    <div className="space-y-3">
      <JobConsole key={job.id} job={job} />
      {job.status !== "running" && (
        <div className="flex justify-end gap-2">
          {job.status === "success" && (
            <Button variant="outline" nativeButton={false} render={<Link href="/backups" />}>
              Go to backups
            </Button>
          )}
          <Button onClick={onDone}>Done</Button>
        </div>
      )}
    </div>
  );
}

export default function RestorePage() {
  const qc = useQueryClient();
  const { data: dests, isLoading: destsLoading } = useDestinations();
  const { data: keyStatus } = useQuery({ queryKey: ["backup-key"], queryFn: () => api.get<KeyStatus>("/backups/key") });
  const [step, setStep] = useState(0);
  const [destId, setDestId] = useState<number | null>(null);
  const [server, setServer] = useState<RestoreServer | null>(null);
  const [keyText, setKeyText] = useState("");
  const [saveKey, setSaveKey] = useState(true);
  const [catalog, setCatalog] = useState<RestoreCatalog | null>(null);
  const [backupId, setBackupId] = useState<string | null>(null);
  const [mode, setMode] = useState<"backup" | "pitr">("backup");
  const [target, setTarget] = useState<number | null>(null);
  const [dbs, setDbs] = useState<string[]>([]);
  const [users, setUsers] = useState(false);
  const [confirm, setConfirm] = useState("");
  const [jobId, setJobId] = useState<string | null>(null);
  const dest = destId ?? dests?.[0]?.id ?? null;
  const useOwnKey = !!keyStatus?.configured && server?.key_id === keyStatus.key_id;
  const chosen = catalog?.backups.find((b) => b.id === backupId) ?? null;

  const scan = useMutation({
    mutationFn: () => api.post<RestoreServer[]>("/restore/scan", { destination_id: dest }),
    onError: (e) => toast.error(e instanceof ApiError ? e.message : "Scan failed"),
  });
  const loadCatalog = useMutation({
    mutationFn: () => api.post<RestoreCatalog>("/restore/catalog", { destination_id: dest, server_id: server!.server_id, key: useOwnKey ? null : keyText }),
    onSuccess: async (c) => {
      if (!c.key_matches) return toast.error("This recovery key does not belong to these backups");
      if (!useOwnKey && saveKey && !keyStatus?.configured) {
        await api.post("/backups/key/import", { secret: keyText }).catch(() => {});
        qc.invalidateQueries({ queryKey: ["backup-key"] });
      }
      setCatalog(c);
      setBackupId(c.backups[0]?.id ?? null);
      setStep(2);
    },
    onError: (e) => toast.error(e instanceof ApiError ? e.message : "Could not read the catalog"),
  });
  const start = useMutation({
    mutationFn: () =>
      api.post<{ job_id: string }>("/restore/start", {
        destination_id: dest,
        server_id: server!.server_id,
        backup_id: backupId,
        pitr_target: chosen?.kind === "physical" && mode === "pitr" ? target : null,
        databases: chosen?.kind === "logical" ? dbs : [],
        include_users: chosen?.kind === "logical" && users,
        key: useOwnKey ? null : keyText,
        confirm,
      }),
    onSuccess: (r) => setJobId(r.job_id),
    onError: (e) => toast.error(e instanceof ApiError ? e.message : "Restore failed to start"),
  });

  const pitrOk = chosen?.kind === "physical" && !!catalog?.pitr_until && catalog.pitr_until > chosen.finished_at;
  const targetValid = mode === "backup" || (target != null && chosen != null && target >= chosen.finished_at && target <= (catalog?.pitr_until ?? 0));

  const reset = () => {
    setStep(0);
    setServer(null);
    setCatalog(null);
    setBackupId(null);
    setConfirm("");
    setJobId(null);
    setKeyText("");
  };

  return (
    <>
      <PageHeader
        title="Restore"
        description="Recover this server — or a brand-new one — from encrypted backups in S3."
        actions={
          step > 0 && !jobId ? (
            <Button variant="ghost" onClick={() => setStep(step - 1)}>
              <ArrowLeft /> Back
            </Button>
          ) : undefined
        }
      />
      {jobId ? (
        <RunningRestore jobId={jobId} onDone={reset} />
      ) : (
        <>
          <Stepper step={step} />

          {step === 0 && (
            <section className="space-y-4 rounded-lg border bg-card p-5">
              {destsLoading ? (
                <Skeleton className="h-10" />
              ) : !dests?.length ? (
                <div className="flex flex-col items-start gap-2 text-[13px]">
                  <p>Add the S3 bucket that holds your backups first.</p>
                  <Button nativeButton={false} render={<Link href="/backups" />}>
                    Add destination
                  </Button>
                  <p className="text-xs text-muted-foreground">On a new server: set up the destination on the Backups page (you&apos;ll be asked for the recovery key here, not there).</p>
                </div>
              ) : (
                <>
                  <div className="flex flex-wrap items-end gap-3">
                    <div className="min-w-60 flex-1 space-y-1.5 sm:max-w-sm">
                      <Label className="text-[13px]">Storage</Label>
                      <NativeSelect value={dest ?? ""} onChange={(e) => setDestId(Number(e.target.value))}>
                        {dests.map((d) => (
                          <option key={d.id} value={d.id}>
                            {d.name} ({d.bucket}/{d.prefix})
                          </option>
                        ))}
                      </NativeSelect>
                    </div>
                    <Button disabled={scan.isPending} onClick={() => scan.mutate()}>
                      {scan.isPending ? <Loader2 className="animate-spin" /> : <Search />} Find backups
                    </Button>
                  </div>
                  {scan.data &&
                    (scan.data.length === 0 ? (
                      <p className="rounded-md border border-dashed p-4 text-center text-[13px] text-muted-foreground">
                        No backups created by this panel were found in this bucket/prefix.
                      </p>
                    ) : (
                      <ul className="space-y-2">
                        {scan.data.map((s) => (
                          <li key={s.server_id}>
                            <button
                              type="button"
                              onClick={() => {
                                setServer(s);
                                setStep(1);
                              }}
                              className="flex w-full items-center gap-3 rounded-md border p-3 text-left hover:bg-muted/40"
                            >
                              <span className="grid size-9 shrink-0 place-items-center rounded-md bg-muted">
                                <Server className="size-4" />
                              </span>
                              <span className="min-w-0 flex-1">
                                <span className="block text-[13px] font-medium">
                                  {s.hostname || "unknown host"}{" "}
                                  {s.this_server && <span className="ml-1 rounded border border-primary/30 bg-primary/10 px-1.5 py-px text-[10px] text-primary">this server</span>}
                                </span>
                                <span className="block truncate font-mono text-[11px] text-muted-foreground">
                                  {s.server_id} · key {s.key_id}
                                </span>
                              </span>
                              <span className="text-xs text-muted-foreground">updated {timeAgo(s.updated_at)}</span>
                            </button>
                          </li>
                        ))}
                      </ul>
                    ))}
                </>
              )}
            </section>
          )}

          {step === 1 && server && (
            <section className="space-y-4 rounded-lg border bg-card p-5">
              {useOwnKey ? (
                <div className="flex gap-3 rounded-md border border-primary/30 bg-primary/5 p-3 text-[13px]">
                  <KeyRound className="mt-0.5 size-4 shrink-0 text-primary" />
                  These backups use this panel&apos;s recovery key ({keyStatus?.key_id}) — nothing to enter.
                </div>
              ) : (
                <>
                  <div className="space-y-1.5">
                    <Label htmlFor="rk" className="text-[13px]">
                      Recovery key for {server.hostname} <span className="font-mono text-xs text-muted-foreground">(key id {server.key_id})</span>
                    </Label>
                    <textarea
                      id="rk"
                      value={keyText}
                      onChange={(e) => setKeyText(e.target.value)}
                      rows={3}
                      spellCheck={false}
                      placeholder="AGE-SECRET-KEY-PQ-1…"
                      className="w-full rounded-lg border border-input bg-transparent p-2.5 font-mono text-xs outline-none focus-visible:border-ring focus-visible:ring-3 focus-visible:ring-ring/50 dark:bg-input/30"
                    />
                    <p className="text-xs text-muted-foreground">Used only for this restore unless you choose to keep it below. It is never sent anywhere except this server.</p>
                  </div>
                  {!keyStatus?.configured && (
                    <label className="flex items-center gap-2 text-[13px]">
                      <Switch size="sm" checked={saveKey} onCheckedChange={setSaveKey} /> Also use this key for this server&apos;s future backups
                    </label>
                  )}
                </>
              )}
              <Button disabled={(!useOwnKey && !keyText.trim().startsWith("AGE-SECRET-KEY-PQ-1")) || loadCatalog.isPending} onClick={() => loadCatalog.mutate()}>
                {loadCatalog.isPending && <Loader2 className="animate-spin" />} Unlock backups
              </Button>
            </section>
          )}

          {step === 2 && catalog && (
            <div className="grid gap-4 xl:grid-cols-[minmax(0,1fr)_24rem]">
              <section className="space-y-2 rounded-lg border bg-card p-4">
                <h2 className="text-sm font-medium">Full backups</h2>
                {catalog.backups.length === 0 ? (
                  <p className="text-[13px] text-muted-foreground">No full backups found.</p>
                ) : (
                  catalog.backups.map((m) => (
                    <BackupCard
                      key={m.id}
                      m={m}
                      installed={catalog.installed_version}
                      selected={m.id === backupId}
                      onSelect={() => {
                        setBackupId(m.id);
                        setDbs(m.databases);
                        setMode("backup");
                        setTarget(null);
                      }}
                    />
                  ))
                )}
              </section>
              <section className="space-y-4 rounded-lg border bg-card p-4">
                <h2 className="text-sm font-medium">Options</h2>
                {!chosen ? (
                  <p className="text-[13px] text-muted-foreground">Select a backup.</p>
                ) : chosen.kind === "physical" ? (
                  <>
                    <label className="flex cursor-pointer items-start gap-3 rounded-md border p-3">
                      <input type="radio" checked={mode === "backup"} onChange={() => setMode("backup")} className="mt-1 accent-[var(--primary)]" />
                      <span>
                        <span className="block text-[13px] font-medium">Restore exactly this backup</span>
                        <span className="block text-xs text-muted-foreground">Data as of {formatTime(chosen.finished_at)}</span>
                      </span>
                    </label>
                    <label className={cn("flex items-start gap-3 rounded-md border p-3", pitrOk ? "cursor-pointer" : "opacity-50")}>
                      <input type="radio" disabled={!pitrOk} checked={mode === "pitr"} onChange={() => { setMode("pitr"); setTarget(catalog.pitr_until); }} className="mt-1 accent-[var(--primary)]" />
                      <span className="min-w-0 flex-1">
                        <span className="flex items-center gap-1.5 text-[13px] font-medium">
                          <Clock className="size-3.5" /> Point in time
                        </span>
                        <span className="block text-xs text-muted-foreground">
                          {pitrOk ? `Roll forward with binary logs to any second until ${formatTime(catalog.pitr_until!)}` : "No binary logs after this backup"}
                        </span>
                        {mode === "pitr" && target != null && (
                          <Input
                            type="datetime-local"
                            step={1}
                            value={toLocalInput(target)}
                            min={toLocalInput(chosen.finished_at)}
                            max={toLocalInput(catalog.pitr_until!)}
                            onChange={(e) => setTarget(fromLocalInput(e.target.value))}
                            className="mt-2"
                          />
                        )}
                        {mode === "pitr" && !targetValid && <span className="mt-1 block text-xs text-destructive">Pick a time between the backup and the last binary log.</span>}
                      </span>
                    </label>
                    <p className="flex gap-2 rounded-md bg-muted/50 p-2.5 text-xs text-muted-foreground">
                      <AlertTriangle className="size-4 shrink-0" /> Replaces the whole server (all databases and users). The current data is moved aside, not deleted.
                    </p>
                  </>
                ) : (
                  <>
                    <div className="space-y-1.5">
                      <p className="text-xs text-muted-foreground">Databases to restore (each is dropped and re-created):</p>
                      <div className="flex flex-wrap gap-1.5">
                        {chosen.databases.map((d) => (
                          <button
                            key={d}
                            type="button"
                            onClick={() => setDbs((x) => (x.includes(d) ? x.filter((y) => y !== d) : [...x, d]))}
                            className={cn("rounded border px-2 py-0.5 font-mono text-xs", dbs.includes(d) ? "border-primary bg-primary/10 text-primary" : "text-muted-foreground")}
                          >
                            {d}
                          </button>
                        ))}
                      </div>
                    </div>
                    <label className="flex items-center gap-2 text-[13px]">
                      <Switch size="sm" checked={users} onCheckedChange={setUsers} /> Also restore users &amp; grants
                    </label>
                  </>
                )}
                <Button
                  className="w-full"
                  disabled={!chosen || !targetValid || (chosen.kind === "logical" && dbs.length === 0)}
                  onClick={() => setStep(3)}
                >
                  Continue
                </Button>
              </section>
            </div>
          )}

          {step === 3 && chosen && (
            <section className="max-w-2xl space-y-4 rounded-lg border bg-card p-5">
              <h2 className="text-sm font-semibold">Review and start</h2>
              <dl className="divide-y rounded-md border text-[13px]">
                {[
                  ["Source", `${server?.hostname} · ${chosen.id}`],
                  ["Backup", `${chosen.kind === "physical" ? "Full physical" : "SQL dump"} from ${formatTime(chosen.started_at)}`],
                  ["Restores to", chosen.kind === "physical" ? (mode === "pitr" && target ? `Point in time: ${formatTime(target)}` : `Backup time: ${formatTime(chosen.finished_at)}`) : `Databases: ${dbs.join(", ")}${users ? " + users" : ""}`],
                  ["MariaDB", chosen.kind === "physical" ? (catalog?.installed_version ? `${catalog.installed_version} (stopped during restore)` : `Will install ${majorMinor(chosen.mariadb_version)}`) : "Stays online"],
                ].map(([k, v]) => (
                  <div key={k} className="flex gap-4 px-3 py-2">
                    <dt className="w-28 shrink-0 text-muted-foreground">{k}</dt>
                    <dd className="min-w-0">{v}</dd>
                  </div>
                ))}
              </dl>
              <div className="space-y-1.5">
                <Label htmlFor="cf" className="text-[13px]">
                  Type <code className="rounded bg-muted px-1 font-mono">restore</code> to continue
                </Label>
                <Input id="cf" value={confirm} onChange={(e) => setConfirm(e.target.value)} autoComplete="off" />
              </div>
              <Button variant="destructive" disabled={confirm !== "restore" || start.isPending} onClick={() => start.mutate()}>
                {start.isPending ? <Loader2 className="animate-spin" /> : <RotateCcw />} Start restore
              </Button>
              <p className="flex items-center gap-1.5 text-xs text-muted-foreground">
                <CheckCircle2 className="size-3.5 text-primary" /> Data is downloaded and checksum-verified before anything on this server changes.
              </p>
            </section>
          )}
        </>
      )}
    </>
  );
}
