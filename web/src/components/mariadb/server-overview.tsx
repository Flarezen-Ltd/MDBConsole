"use client";

import { useEffect, useRef, useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { toast } from "sonner";
import { AlertTriangle, Loader2, Play, RefreshCw, RotateCw, Square, Trash2 } from "lucide-react";
import { api, ApiError } from "@/lib/api";
import type { MariaDbStatus } from "@/lib/types";
import { formatBytes, formatDuration } from "@/lib/format";
import { cn } from "@/lib/utils";
import { PanelCard } from "@/components/panel/panel-card";
import { StatCard } from "@/components/panel/stat-card";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { Switch } from "@/components/ui/switch";
import { Tabs, TabsContent, TabsList, TabsTrigger } from "@/components/ui/tabs";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { Activity, Database, HardDrive, Users } from "lucide-react";
import { RestartBanner } from "@/components/config/restart-banner";

export function ServiceBadge({ state }: { state: string }) {
  const map: Record<string, { label: string; cls: string; dot: string }> = {
    active: { label: "Running", cls: "text-emerald-700 dark:text-emerald-400", dot: "bg-success" },
    inactive: { label: "Stopped", cls: "text-muted-foreground", dot: "bg-muted-foreground" },
    failed: { label: "Failed", cls: "text-destructive", dot: "bg-destructive" },
    activating: { label: "Starting", cls: "text-sky-700 dark:text-sky-400", dot: "bg-sky-500 animate-pulse" },
    deactivating: { label: "Stopping", cls: "text-amber-700 dark:text-warning", dot: "bg-warning animate-pulse" },
  };
  const s = map[state] ?? { label: state || "Unknown", cls: "text-muted-foreground", dot: "bg-muted-foreground" };
  return (
    <span className={cn("inline-flex items-center gap-1.5 rounded-md border bg-background px-2 py-0.5 text-xs font-medium", s.cls)}>
      <span className={cn("size-1.5 rounded-full", s.dot)} />
      {s.label}
    </span>
  );
}

function KV({ rows }: { rows: [string, React.ReactNode][] }) {
  return (
    <dl className="divide-y text-[13px]">
      {rows.map(([k, v]) => (
        <div key={k} className="flex items-center justify-between gap-4 py-2 first:pt-0 last:pb-0">
          <dt className="shrink-0 text-muted-foreground">{k}</dt>
          <dd className="min-w-0 truncate text-right font-medium">{v}</dd>
        </div>
      ))}
    </dl>
  );
}

function Flag({ on, onLabel = "Enabled", offLabel = "Disabled" }: { on: boolean; onLabel?: string; offLabel?: string }) {
  return (
    <span className={cn("inline-flex items-center gap-1.5", on ? "text-emerald-700 dark:text-emerald-400" : "text-muted-foreground")}>
      <span className={cn("size-1.5 rounded-full", on ? "bg-success" : "bg-muted-foreground/60")} />
      {on ? onLabel : offLabel}
    </span>
  );
}

export function ServiceActions({ status }: { status: MariaDbStatus }) {
  const qc = useQueryClient();
  const svc = useMutation({
    mutationFn: (action: "start" | "stop" | "restart") => api.post("/mariadb/service", { action }),
    onSuccess: (_d, action) => {
      toast.success(`MariaDB ${action === "stop" ? "stopped" : action === "start" ? "started" : "restarted"}`);
      qc.invalidateQueries({ queryKey: ["mariadb-status"] });
    },
    onError: (e) => toast.error(e instanceof ApiError ? e.message : "Service action failed"),
  });
  const running = status.service.active_state === "active";
  const busy = svc.isPending ? svc.variables : null;
  return (
    <>
      {running ? (
        <Button variant="outline" disabled={svc.isPending} onClick={() => svc.mutate("stop")}>
          {busy === "stop" ? <Loader2 className="animate-spin" /> : <Square />} Stop
        </Button>
      ) : (
        <Button variant="outline" disabled={svc.isPending} onClick={() => svc.mutate("start")}>
          {busy === "start" ? <Loader2 className="animate-spin" /> : <Play />} Start
        </Button>
      )}
      <Button disabled={svc.isPending} onClick={() => svc.mutate("restart")}>
        {busy === "restart" ? <Loader2 className="animate-spin" /> : <RotateCw />} Restart
      </Button>
    </>
  );
}

function LogsPanel() {
  const { data, isFetching, refetch } = useQuery({
    queryKey: ["mariadb-logs"],
    queryFn: () => api.get<{ text: string }>("/mariadb/logs?lines=300"),
  });
  const preRef = useRef<HTMLPreElement>(null);
  useEffect(() => {
    if (preRef.current) preRef.current.scrollTop = preRef.current.scrollHeight;
  }, [data]);
  return (
    <PanelCard
      title="Service log"
      description="journalctl -u mariadb"
      bodyClassName="p-0"
      action={
        <Button variant="ghost" size="sm" onClick={() => refetch()} disabled={isFetching}>
          <RefreshCw className={cn(isFetching && "animate-spin")} /> Refresh
        </Button>
      }
    >
      <pre ref={preRef} className="h-[28rem] overflow-auto rounded-b-lg bg-[oklch(0.17_0.008_165)] p-4 font-mono text-xs leading-relaxed whitespace-pre-wrap text-zinc-200">
        {data?.text || "No log entries."}
      </pre>
    </PanelCard>
  );
}

function DangerZone({ onStarted }: { onStarted: (jobId: string) => void }) {
  const qc = useQueryClient();
  const [open, setOpen] = useState(false);
  const [purge, setPurge] = useState(false);
  const [confirm, setConfirm] = useState("");
  const uninstall = useMutation({
    mutationFn: () => api.post<{ job_id: string }>("/mariadb/uninstall", { confirm, purge_data: purge }),
    onSuccess: ({ job_id }) => {
      setOpen(false);
      qc.invalidateQueries({ queryKey: ["mariadb-status"] });
      onStarted(job_id);
    },
    onError: (e) => toast.error(e instanceof ApiError ? e.message : "Failed to start uninstall"),
  });
  return (
    <section className="rounded-lg border border-destructive/30 bg-card">
      <div className="flex flex-col gap-3 p-4 sm:flex-row sm:items-center">
        <span className="grid size-9 shrink-0 place-items-center rounded-md bg-destructive/10 text-destructive">
          <AlertTriangle className="size-4.5" />
        </span>
        <div className="min-w-0 flex-1">
          <p className="text-sm font-medium">Uninstall MariaDB</p>
          <p className="text-[13px] text-muted-foreground">Removes packages, repository and panel config. Data can optionally be kept.</p>
        </div>
        <Button variant="destructive" onClick={() => setOpen(true)}>
          <Trash2 /> Uninstall
        </Button>
      </div>
      <Dialog open={open} onOpenChange={setOpen}>
        <DialogContent>
          <DialogHeader>
            <DialogTitle>Uninstall MariaDB?</DialogTitle>
            <DialogDescription>
              The service will be stopped and all MariaDB packages removed. Make sure you have a backup.
            </DialogDescription>
          </DialogHeader>
          <div className="space-y-4">
            <label className="flex items-start justify-between gap-4 rounded-md border p-3">
              <span>
                <span className="block text-[13px] font-medium">Also delete all data</span>
                <span className="block text-xs text-muted-foreground">Permanently removes /var/lib/mysql and /etc/mysql. Cannot be undone.</span>
              </span>
              <Switch checked={purge} onCheckedChange={setPurge} />
            </label>
            <div className="space-y-1.5">
              <Label htmlFor="confirm-uninstall" className="text-[13px]">
                Type <code className="rounded bg-muted px-1 font-mono">uninstall</code> to confirm
              </Label>
              <Input id="confirm-uninstall" value={confirm} onChange={(e) => setConfirm(e.target.value)} autoComplete="off" />
            </div>
          </div>
          <DialogFooter>
            <Button variant="outline" onClick={() => setOpen(false)}>
              Cancel
            </Button>
            <Button variant="destructive" disabled={confirm !== "uninstall" || uninstall.isPending} onClick={() => uninstall.mutate()}>
              {uninstall.isPending && <Loader2 className="animate-spin" />} {purge ? "Uninstall & delete data" : "Uninstall"}
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>
    </section>
  );
}

export function ServerOverview({ status, onJob }: { status: MariaDbStatus; onJob: (jobId: string) => void }) {
  const s = status.server;
  const running = status.service.active_state === "active";
  return (
    <Tabs defaultValue="overview">
      <TabsList variant="line" className="mb-4 h-9 border-b w-full justify-start rounded-none p-0">
        <TabsTrigger value="overview" className="flex-none px-3">Overview</TabsTrigger>
        <TabsTrigger value="logs" className="flex-none px-3">Logs</TabsTrigger>
        <TabsTrigger value="danger" className="flex-none px-3">Danger zone</TabsTrigger>
      </TabsList>

      <TabsContent value="overview" className="space-y-4">
        {running && <RestartBanner pending={status.pending_restart ?? []} />}
        {!running && (
          <div className="rounded-lg border border-warning/40 bg-warning/10 px-4 py-3 text-[13px]">
            MariaDB is <b>{status.service.active_state}</b>. Start the service to see live server information.
          </div>
        )}
        {status.sql_error && running && (
          <div className="rounded-lg border border-destructive/30 bg-destructive/5 px-4 py-3 text-[13px] text-destructive">
            Panel could not query MariaDB: {status.sql_error}
          </div>
        )}

        <div className="grid gap-4 sm:grid-cols-2 xl:grid-cols-4">
          <StatCard label="Uptime" value={s ? formatDuration(s.uptime) : "—"} hint={s ? `${s.questions.toLocaleString()} queries served` : undefined} icon={Activity} />
          <StatCard
            label="Connections"
            value={s ? s.threads_connected : "—"}
            hint={s ? `${s.threads_running} running · peak ${s.max_used_connections}` : undefined}
            icon={Users}
            percent={s ? (s.threads_connected / Math.max(1, s.max_connections)) * 100 : undefined}
          />
          <StatCard label="Databases" value={s ? s.databases : "—"} hint={s ? `${formatBytes(s.data_size)} on disk` : undefined} icon={Database} />
          <StatCard
            label="Service memory"
            value={status.service.memory_bytes ? formatBytes(status.service.memory_bytes) : "—"}
            hint={s ? `Buffer pool ${formatBytes(s.buffer_pool_size)}` : undefined}
            icon={HardDrive}
          />
        </div>

        <div className="grid gap-4 xl:grid-cols-3">
          <PanelCard title="Server">
            <KV
              rows={[
                ["Version", s?.version ?? status.version ?? "—"],
                ["Distribution", s?.version_comment ?? "—"],
                ["Service", <Flag key="e" on={status.service.enabled === "enabled"} onLabel="Starts on boot" offLabel="Not enabled on boot" />],
                ["Main PID", status.service.main_pid || "—"],
                ["Server ID", s?.server_id ?? "—"],
              ]}
            />
          </PanelCard>
          <PanelCard title="Network & storage">
            <KV
              rows={[
                ["Listen", s ? `${s.bind_address}:${s.port}` : "—"],
                ["Socket", s?.socket ?? "—"],
                ["Data directory", s?.datadir ?? "—"],
                ["Charset", s ? `${s.charset} / ${s.collation}` : "—"],
                ["Max connections", s?.max_connections ?? "—"],
              ]}
            />
          </PanelCard>
          <PanelCard title="Replication readiness" description="Galera-ready primary node">
            <KV
              rows={[
                ["Binary log", <Flag key="b" on={!!s?.log_bin} />],
                ["GTID position", s?.gtid_current_pos || "—"],
                ["Galera package", <Flag key="g" on={status.galera_installed} onLabel="Installed" offLabel="Missing" />],
                ["wsrep", <Flag key="w" on={!!s?.wsrep_on} onLabel="Clustering" offLabel="Standalone" />],
                ["Cluster / node", s ? `${s.wsrep_cluster_name || "—"} / ${s.wsrep_node_name || "—"}` : "—"],
              ]}
            />
          </PanelCard>
        </div>
        <p className="text-xs text-muted-foreground">
          Panel-managed config: <code className="rounded bg-muted px-1 font-mono">{status.config_path}</code>
          {!status.managed && " (not present — this MariaDB was not installed by the panel)"}
        </p>
      </TabsContent>

      <TabsContent value="logs">
        <LogsPanel />
      </TabsContent>

      <TabsContent value="danger">
        <DangerZone onStarted={onJob} />
      </TabsContent>
    </Tabs>
  );
}
