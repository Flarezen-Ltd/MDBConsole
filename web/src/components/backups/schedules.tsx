"use client";

import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { toast } from "sonner";
import { CalendarClock, HardDrive, Layers, Loader2, Pencil, Play, Plus, ScrollText, Trash2 } from "lucide-react";
import { api, ApiError } from "@/lib/api";
import type { BackupKind, Database, Schedule } from "@/lib/types";
import { formatTime, timeAgo } from "@/lib/format";
import { cn } from "@/lib/utils";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { NativeSelect } from "@/components/ui/native-select";
import { Switch } from "@/components/ui/switch";
import { Skeleton } from "@/components/ui/skeleton";
import { JobDialog } from "@/components/panel/job-dialog";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { DAYS, describeCron, fromCron, toCron, type Freq } from "./cron";
import { useDestinations } from "./destinations";

export const KINDS: { id: BackupKind; label: string; short: string; hint: string; icon: typeof HardDrive }[] = [
  { id: "physical", label: "Full · physical snapshot", short: "Full physical", hint: "mariadb-backup of the whole server. Fastest to restore; base for point-in-time recovery. Same MariaDB major version needed to restore.", icon: HardDrive },
  { id: "logical", label: "Full · SQL dump", short: "SQL dump", hint: "mariadb-dump per database + users. Portable across MariaDB versions; restore single databases.", icon: ScrollText },
  { id: "binlog", label: "Incremental · binary logs", short: "Binlog", hint: "Ships new binary logs every few minutes. Together with a physical backup this enables restore to any point in time.", icon: Layers },
];

const DEFAULT_FREQ: Record<BackupKind, Freq> = {
  physical: { type: "daily", hour: 3, minute: 0 },
  logical: { type: "weekly", day: 0, hour: 4, minute: 0 },
  binlog: { type: "minutes", every: 5 },
};

function FreqEditor({ kind, value, onChange }: { kind: BackupKind; value: Freq; onChange: (f: Freq) => void }) {
  const time = (h: number, m: number, set: (h: number, m: number) => void) => (
    <Input
      type="time"
      value={`${String(h).padStart(2, "0")}:${String(m).padStart(2, "0")}`}
      onChange={(e) => {
        const [hh, mm] = e.target.value.split(":").map(Number);
        if (!Number.isNaN(hh) && !Number.isNaN(mm)) set(hh, mm);
      }}
      className="w-32"
    />
  );
  return (
    <div className="space-y-2">
      <NativeSelect
        value={value.type}
        onChange={(e) => {
          const t = e.target.value as Freq["type"];
          onChange(
            t === "minutes" ? { type: t, every: 5 } : t === "hourly" ? { type: t, minute: 0 } : t === "daily" ? { type: t, hour: 3, minute: 0 } : t === "weekly" ? { type: t, day: 0, hour: 3, minute: 0 } : { type: "custom", cron: toCron(value) },
          );
        }}
      >
        {kind === "binlog" && <option value="minutes">Every N minutes</option>}
        <option value="hourly">Every hour</option>
        <option value="daily">Every day</option>
        <option value="weekly">Every week</option>
        <option value="custom">Custom (cron)</option>
      </NativeSelect>
      <div className="flex flex-wrap items-center gap-2 text-[13px]">
        {value.type === "minutes" && (
          <>
            every
            <NativeSelect value={value.every} onChange={(e) => onChange({ ...value, every: Number(e.target.value) })} className="w-24">
              {[1, 2, 5, 10, 15, 30].map((n) => (
                <option key={n} value={n}>
                  {n}
                </option>
              ))}
            </NativeSelect>
            minutes
          </>
        )}
        {value.type === "hourly" && (
          <>
            at minute
            <Input type="number" min={0} max={59} value={value.minute} onChange={(e) => onChange({ ...value, minute: Math.min(59, Math.max(0, Number(e.target.value))) })} className="w-20" />
          </>
        )}
        {value.type === "daily" && <>at {time(value.hour, value.minute, (h, m) => onChange({ ...value, hour: h, minute: m }))}</>}
        {value.type === "weekly" && (
          <>
            on
            <NativeSelect value={value.day} onChange={(e) => onChange({ ...value, day: Number(e.target.value) })} className="w-36">
              {DAYS.map((d, i) => (
                <option key={d} value={i}>
                  {d}
                </option>
              ))}
            </NativeSelect>
            at {time(value.hour, value.minute, (h, m) => onChange({ ...value, hour: h, minute: m }))}
          </>
        )}
        {value.type === "custom" && (
          <Input value={value.cron} onChange={(e) => onChange({ type: "custom", cron: e.target.value })} className="font-mono" placeholder="m h dom mon dow" />
        )}
      </div>
      <p className="text-xs text-muted-foreground">Server local time · {describeCron(toCron(value))}</p>
    </div>
  );
}

function ScheduleDialog({ initial, onClose }: { initial: Schedule | null; onClose: () => void }) {
  const qc = useQueryClient();
  const { data: dests } = useDestinations();
  const { data: dbs } = useQuery({ queryKey: ["databases"], queryFn: () => api.get<Database[]>("/databases") });
  const userDbs = (dbs ?? []).filter((d) => !d.system).map((d) => d.name);
  const [kind, setKind] = useState<BackupKind>(initial?.kind ?? "physical");
  const [name, setName] = useState(initial?.name ?? "Nightly full backup");
  const [dest, setDest] = useState<number | "">(initial?.destination_id ?? "");
  const [freq, setFreq] = useState<Freq>(initial ? fromCron(initial.cron) : DEFAULT_FREQ.physical);
  const [allDbs, setAllDbs] = useState(!initial?.databases_list?.length);
  const [picked, setPicked] = useState<string[]>(initial?.databases_list ?? []);
  const [keepCount, setKeepCount] = useState(initial?.keep_count ?? 7);
  const [keepDays, setKeepDays] = useState(initial?.keep_days ?? 0);
  const [enabled, setEnabled] = useState(initial?.enabled ?? true);
  const destId = dest === "" ? dests?.[0]?.id : dest;

  const pickKind = (k: BackupKind) => {
    setKind(k);
    if (!initial) {
      setFreq(DEFAULT_FREQ[k]);
      setName(k === "physical" ? "Nightly full backup" : k === "logical" ? "Weekly SQL dump" : "Binlog every 5 minutes");
      setKeepCount(k === "logical" ? 4 : 7);
    }
  };

  const save = useMutation({
    mutationFn: () => {
      const body = {
        name,
        kind,
        destination_id: destId,
        cron: toCron(freq),
        databases: kind === "logical" && !allDbs ? picked : null,
        keep_count: keepCount,
        keep_days: keepDays,
        enabled,
      };
      return initial ? api.post(`/backups/schedules/${initial.id}`, body) : api.post("/backups/schedules", body);
    },
    onSuccess: () => {
      toast.success(initial ? "Schedule updated" : "Schedule created");
      qc.invalidateQueries({ queryKey: ["backup-schedules"] });
      onClose();
    },
    onError: (e) => toast.error(e instanceof ApiError ? e.message : "Save failed"),
  });

  return (
    <Dialog open onOpenChange={(o) => !o && onClose()}>
      <DialogContent className="max-h-[90dvh] overflow-y-auto sm:max-w-2xl">
        <DialogHeader>
          <DialogTitle>{initial ? "Edit schedule" : "New backup schedule"}</DialogTitle>
          <DialogDescription>Choose what to back up, where to, how often and how long to keep it.</DialogDescription>
        </DialogHeader>
        <div className="grid gap-2 sm:grid-cols-3">
          {KINDS.map((k) => (
            <button
              key={k.id}
              type="button"
              disabled={!!initial}
              onClick={() => pickKind(k.id)}
              className={cn(
                "rounded-md border p-3 text-left transition-colors disabled:cursor-default",
                kind === k.id ? "border-primary bg-primary/[0.05] ring-1 ring-primary" : "hover:bg-muted/50 disabled:opacity-50",
              )}
            >
              <k.icon className={cn("mb-1.5 size-4", kind === k.id ? "text-primary" : "text-muted-foreground")} />
              <span className="block text-[13px] font-medium">{k.label}</span>
              <span className="mt-0.5 block text-[11px] leading-snug text-muted-foreground">{k.hint}</span>
            </button>
          ))}
        </div>
        <div className="grid gap-4 sm:grid-cols-2">
          <div className="space-y-1.5">
            <Label className="text-[13px]">Name</Label>
            <Input value={name} onChange={(e) => setName(e.target.value)} />
          </div>
          <div className="space-y-1.5">
            <Label className="text-[13px]">Destination</Label>
            <NativeSelect value={destId ?? ""} onChange={(e) => setDest(Number(e.target.value))}>
              {dests?.map((d) => (
                <option key={d.id} value={d.id}>
                  {d.name} ({d.bucket})
                </option>
              ))}
            </NativeSelect>
          </div>
          <div className="space-y-1.5 sm:col-span-2">
            <Label className="text-[13px]">Frequency</Label>
            <FreqEditor kind={kind} value={freq} onChange={setFreq} />
          </div>
          {kind === "logical" && (
            <div className="space-y-2 sm:col-span-2">
              <label className="flex items-center gap-2 text-[13px]">
                <Switch size="sm" checked={allDbs} onCheckedChange={setAllDbs} /> All databases (including ones created later)
              </label>
              {!allDbs && (
                <div className="flex flex-wrap gap-1.5">
                  {userDbs.map((d) => (
                    <button
                      key={d}
                      type="button"
                      onClick={() => setPicked((p) => (p.includes(d) ? p.filter((x) => x !== d) : [...p, d]))}
                      className={cn("rounded border px-2 py-0.5 font-mono text-xs", picked.includes(d) ? "border-primary bg-primary/10 text-primary" : "text-muted-foreground")}
                    >
                      {d}
                    </button>
                  ))}
                </div>
              )}
            </div>
          )}
          {kind !== "binlog" ? (
            <>
              <div className="space-y-1.5">
                <Label className="text-[13px]">Keep the last N backups</Label>
                <Input type="number" min={0} max={1000} value={keepCount} onChange={(e) => setKeepCount(Math.max(0, Number(e.target.value)))} />
              </div>
              <div className="space-y-1.5">
                <Label className="text-[13px]">…and delete those older than (days, 0 = off)</Label>
                <Input type="number" min={0} max={3650} value={keepDays} onChange={(e) => setKeepDays(Math.max(0, Number(e.target.value)))} />
              </div>
            </>
          ) : (
            <p className="rounded-md bg-muted/50 p-2.5 text-xs text-muted-foreground sm:col-span-2">
              Binary logs older than the oldest remaining physical backup are pruned automatically, since they can no longer be replayed.
            </p>
          )}
          <label className="flex items-center gap-2 text-[13px] sm:col-span-2">
            <Switch size="sm" checked={enabled} onCheckedChange={setEnabled} /> Enabled
          </label>
        </div>
        <DialogFooter>
          <Button variant="outline" onClick={onClose}>
            Cancel
          </Button>
          <Button disabled={!name || !destId || save.isPending || (kind === "logical" && !allDbs && picked.length === 0)} onClick={() => save.mutate()}>
            {save.isPending && <Loader2 className="animate-spin" />} {initial ? "Save" : "Create schedule"}
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}

export function Schedules({ disabled }: { disabled: boolean }) {
  const qc = useQueryClient();
  const { data: dests } = useDestinations();
  const { data, isLoading } = useQuery({ queryKey: ["backup-schedules"], queryFn: () => api.get<Schedule[]>("/backups/schedules"), refetchInterval: 30_000 });
  const [editing, setEditing] = useState<{ s: Schedule | null } | null>(null);
  const [toDelete, setToDelete] = useState<Schedule | null>(null);
  const [jobId, setJobId] = useState<string | null>(null);
  const run = useMutation({
    mutationFn: (s: Schedule) => api.post<{ job_id: string }>(`/backups/schedules/${s.id}/run`),
    onSuccess: (r) => {
      setJobId(r.job_id);
      qc.invalidateQueries({ queryKey: ["backup-schedules"] });
    },
    onError: (e) => toast.error(e instanceof ApiError ? e.message : "Failed"),
  });
  const del = useMutation({
    mutationFn: (s: Schedule) => api.del(`/backups/schedules/${s.id}`),
    onSuccess: () => {
      setToDelete(null);
      qc.invalidateQueries({ queryKey: ["backup-schedules"] });
    },
  });
  const noDest = !dests?.length;

  return (
    <div className="space-y-3">
      <div className="flex items-center justify-end gap-3">
        {noDest && <span className="text-xs text-muted-foreground">Add a destination first</span>}
        <Button disabled={disabled || noDest} onClick={() => setEditing({ s: null })}>
          <Plus /> New schedule
        </Button>
      </div>
      {isLoading ? (
        <Skeleton className="h-28 rounded-lg" />
      ) : !data?.length ? (
        <div className="flex flex-col items-center gap-2 rounded-lg border border-dashed bg-card px-4 py-12 text-center">
          <CalendarClock className="size-7 text-muted-foreground" />
          <p className="text-sm font-medium">No schedules</p>
          <p className="max-w-lg text-[13px] text-muted-foreground">
            A good start: a daily physical backup plus binlog shipping every 5 minutes — that lets you restore to any minute of the last week.
          </p>
        </div>
      ) : (
        <section className="overflow-hidden rounded-lg border bg-card">
          <ul className="divide-y">
            {data.map((s) => {
              const k = KINDS.find((x) => x.id === s.kind)!;
              return (
                <li key={s.id} className={cn("flex flex-col gap-2 px-4 py-3 sm:flex-row sm:items-center", !s.enabled && "opacity-60")}>
                  <span className="grid size-9 shrink-0 place-items-center rounded-md bg-primary/10 text-primary">
                    <k.icon className="size-4" />
                  </span>
                  <div className="min-w-0 flex-1">
                    <p className="truncate text-[13px] font-medium">
                      {s.name} <span className="ml-1 rounded border px-1.5 py-px text-[10px] font-normal text-muted-foreground">{k.short}</span>
                    </p>
                    <p className="truncate text-xs text-muted-foreground">
                      {describeCron(s.cron)} → {dests?.find((d) => d.id === s.destination_id)?.name ?? "?"}
                      {s.kind !== "binlog" && ` · keep ${s.keep_count}${s.keep_days ? ` / ${s.keep_days}d` : ""}`}
                      {s.databases_list?.length ? ` · ${s.databases_list.join(", ")}` : ""}
                    </p>
                  </div>
                  <div className="text-xs text-muted-foreground sm:w-44 sm:text-right">
                    <p>Last: {s.last_run_at ? timeAgo(s.last_run_at) : "never"}</p>
                    <p title={s.next_run_at ? formatTime(s.next_run_at) : ""}>Next: {s.enabled && s.next_run_at ? formatTime(s.next_run_at) : "—"}</p>
                  </div>
                  <div className="flex shrink-0 gap-1">
                    <Button variant="outline" size="sm" disabled={disabled || run.isPending} onClick={() => run.mutate(s)}>
                      <Play /> Run now
                    </Button>
                    <Button variant="ghost" size="icon-sm" aria-label="Edit schedule" onClick={() => setEditing({ s })}>
                      <Pencil />
                    </Button>
                    <Button variant="ghost" size="icon-sm" aria-label="Delete schedule" onClick={() => setToDelete(s)}>
                      <Trash2 />
                    </Button>
                  </div>
                </li>
              );
            })}
          </ul>
        </section>
      )}
      {editing && <ScheduleDialog initial={editing.s} onClose={() => setEditing(null)} />}
      <JobDialog
        jobId={jobId}
        onClose={() => {
          setJobId(null);
          qc.invalidateQueries({ queryKey: ["backup-history"] });
          qc.invalidateQueries({ queryKey: ["backup-binlogs"] });
        }}
      />
      <Dialog open={!!toDelete} onOpenChange={(o) => !o && setToDelete(null)}>
        <DialogContent>
          <DialogHeader>
            <DialogTitle>Delete schedule “{toDelete?.name}”?</DialogTitle>
            <DialogDescription>Existing backups are kept. No new backups will run for this schedule.</DialogDescription>
          </DialogHeader>
          <DialogFooter>
            <Button variant="outline" onClick={() => setToDelete(null)}>
              Cancel
            </Button>
            <Button variant="destructive" onClick={() => toDelete && del.mutate(toDelete)}>
              Delete schedule
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>
    </div>
  );
}
