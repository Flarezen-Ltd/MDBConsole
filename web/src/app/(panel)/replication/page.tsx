"use client";

import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { toast } from "sonner";
import { CheckCircle2, Copy, Loader2, Pause, Play, Plug, Server, Trash2, TriangleAlert, XCircle } from "lucide-react";
import { api, ApiError } from "@/lib/api";
import { cn } from "@/lib/utils";
import { PageHeader } from "@/components/panel/page-header";
import { PanelCard } from "@/components/panel/panel-card";
import { JobDialog } from "@/components/panel/job-dialog";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { useConfirm } from "@/components/ui/confirm";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { Skeleton } from "@/components/ui/skeleton";
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog";

interface ReplicaStatus {
  Slave_IO_Running: string;
  Slave_SQL_Running: string;
  Seconds_Behind_Master: number | null;
  Master_Host: string;
  Master_Port: number;
  Last_IO_Error: string;
  Last_SQL_Error: string;
  Gtid_IO_Pos: string;
}
interface Status {
  role: "standalone" | "primary" | "replica" | "galera";
  error?: string;
  read_only: boolean;
  server_id: string | null;
  gtid_binlog_pos: string | null;
  gtid_current_pos: string | null;
  primary_address: string | null;
  replica: ReplicaStatus | null;
  connected_replicas: { ID: number; HOST: string; TIME: number }[];
  accounts: { User: string; Host: string }[];
  active_job: string | null;
  address_guess: string | null;
}

const err = (e: unknown, fallback: string) => (e instanceof ApiError ? e.message : fallback);

function Flag({ ok, label }: { ok: boolean; label: string }) {
  return (
    <span className={cn("inline-flex items-center gap-1.5 text-[13px]", ok ? "text-emerald-700 dark:text-emerald-400" : "text-destructive")}>
      {ok ? <CheckCircle2 className="size-4" /> : <XCircle className="size-4" />} {label}
    </span>
  );
}

function Row({ k, v }: { k: string; v: React.ReactNode }) {
  return (
    <>
      <dt className="text-muted-foreground">{k}</dt>
      <dd className="font-mono text-xs break-all">{v ?? "—"}</dd>
    </>
  );
}

function ReplicaCard({ s, refresh }: { s: Status; refresh: () => void }) {
  const r = s.replica!;
  const [promote, setPromote] = useState(false);
  const [text, setText] = useState("");
  const running = r.Slave_IO_Running === "Yes" && r.Slave_SQL_Running === "Yes";
  const act = useMutation({
    mutationFn: (p: string) => api.post(`/cluster/replica/${p}`, p === "promote" ? { confirm: text } : {}),
    onSuccess: (_, p) => {
      toast.success(p === "promote" ? "This server is now a standalone primary" : p === "stop" ? "Replication paused" : "Replication resumed");
      setPromote(false);
      setText("");
      refresh();
    },
    onError: (e) => toast.error(err(e, "Failed")),
  });
  const error = r.Last_SQL_Error || r.Last_IO_Error;
  return (
    <PanelCard
      title="Replica status"
      description={`Following ${s.primary_address ?? `${r.Master_Host}:${r.Master_Port}`}. This server is read-only.`}
      action={<Badge variant={running ? "default" : "destructive"}>{running ? "Running" : "Attention"}</Badge>}
    >
      <div className="space-y-4">
        <div className="flex flex-wrap gap-x-6 gap-y-2">
          <Flag ok={r.Slave_IO_Running === "Yes"} label="Receiving changes" />
          <Flag ok={r.Slave_SQL_Running === "Yes"} label="Applying changes" />
          <span className="text-[13px]">
            Lag <strong className="font-medium">{r.Seconds_Behind_Master === null ? "—" : `${r.Seconds_Behind_Master}s`}</strong>
          </span>
        </div>
        {error && (
          <p className="flex items-start gap-2 rounded-md border border-destructive/25 bg-destructive/5 px-3 py-2 text-[13px] break-words text-destructive">
            <TriangleAlert className="mt-0.5 size-4 shrink-0" /> {error}
          </p>
        )}
        <dl className="grid gap-x-6 gap-y-1.5 text-[13px] sm:grid-cols-[auto_1fr]">
          <Row k="Received up to" v={r.Gtid_IO_Pos} />
          <Row k="Applied position" v={s.gtid_current_pos} />
        </dl>
        <div className="flex flex-wrap gap-2 border-t pt-3">
          {running ? (
            <Button variant="outline" onClick={() => act.mutate("stop")} disabled={act.isPending}>
              <Pause /> Pause
            </Button>
          ) : (
            <Button variant="outline" onClick={() => act.mutate("start")} disabled={act.isPending}>
              <Play /> Resume
            </Button>
          )}
          <Button variant="outline" className="text-destructive" onClick={() => setPromote(true)}>
            <Server /> Promote to primary
          </Button>
        </div>
      </div>
      <Dialog open={promote} onOpenChange={setPromote}>
        <DialogContent className="sm:max-w-md">
          <DialogHeader>
            <DialogTitle>Promote this server to primary</DialogTitle>
            <DialogDescription>
              It stops following {s.primary_address} and accepts writes. Do this when the old primary is gone. Make sure your applications no longer write to the old
              primary, or the two will diverge.
            </DialogDescription>
          </DialogHeader>
          <div className="space-y-1.5">
            <Label htmlFor="pc">Type promote to confirm</Label>
            <Input id="pc" value={text} onChange={(e) => setText(e.target.value)} autoComplete="off" />
          </div>
          <DialogFooter>
            <Button variant="destructive" disabled={text !== "promote" || act.isPending} onClick={() => act.mutate("promote")}>
              Promote
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>
    </PanelCard>
  );
}

function AddReplicaCard({ s, refresh }: { s: Status; refresh: () => void }) {
  const ask = useConfirm();
  const [address, setAddress] = useState(s.address_guess ?? "");
  const [token, setToken] = useState<string | null>(null);
  const make = useMutation({
    mutationFn: () => api.post<{ token: string }>("/cluster/token", { purpose: "replica", address }),
    onSuccess: (r) => setToken(r.token),
    onError: (e) => toast.error(err(e, "Could not create the token")),
  });
  const revoke = useMutation({
    mutationFn: (a: { User: string; Host: string }) => api.post("/cluster/primary/revoke", { user: a.User, host: a.Host }),
    onSuccess: () => {
      toast.success("Access removed");
      refresh();
    },
    onError: (e) => toast.error(err(e, "Failed")),
  });
  return (
    <PanelCard title="Add a replica" description="Create a one-time token here, then paste it on the server that should become the replica.">
      <div className="space-y-4">
        <form
          className="flex flex-col gap-3 sm:flex-row sm:items-end"
          onSubmit={(e) => {
            e.preventDefault();
            make.mutate();
          }}
        >
          <div className="flex-1 space-y-1.5">
            <Label htmlFor="addr">This server&apos;s public address</Label>
            <Input id="addr" value={address} onChange={(e) => setAddress(e.target.value)} placeholder="203.0.113.10" required />
          </div>
          <Button type="submit" disabled={make.isPending}>
            {make.isPending && <Loader2 className="animate-spin" />} Create token
          </Button>
        </form>
        {token && (
          <div className="space-y-2 rounded-md border bg-muted/40 p-3">
            <p className="text-xs text-muted-foreground">Valid for 1 hour, works once. On the replica server open Replication and paste it.</p>
            <code className="block max-h-24 overflow-auto font-mono text-xs break-all select-all">{token}</code>
            <Button size="sm" variant="outline" onClick={() => navigator.clipboard.writeText(token).then(() => toast.success("Copied"))}>
              <Copy /> Copy
            </Button>
          </div>
        )}
        <p className="text-xs text-muted-foreground">
          The replica gets a replication-only account and database port access limited to its own IP address. Traffic between the servers is not encrypted by MariaDB, so
          use a private network or VPN between them when you can.
        </p>

        {(s.connected_replicas.length > 0 || s.accounts.length > 0) && (
          <div className="border-t pt-3">
            <h3 className="mb-2 text-[13px] font-medium">Replicas</h3>
            <ul className="divide-y rounded-md border text-[13px]">
              {s.accounts.map((a) => {
                const online = s.connected_replicas.some((c) => c.HOST.startsWith(`${a.Host}:`));
                return (
                  <li key={`${a.User}@${a.Host}`} className="flex items-center justify-between gap-3 px-3 py-2">
                    <span className="min-w-0">
                      <span className="font-mono">{a.Host}</span>
                      <span className="ml-2 text-xs text-muted-foreground">{a.User}</span>
                    </span>
                    <span className="flex items-center gap-2">
                      <Badge variant={online ? "default" : "secondary"}>{online ? "Connected" : "Not connected"}</Badge>
                      <Button
                        size="icon-sm"
                        variant="ghost"
                        aria-label={`Remove access for ${a.Host}`}
                        onClick={() => ask({ title: `Remove replication access for ${a.Host}?`, description: "That replica will stop receiving changes.", confirmLabel: "Remove", destructive: true }).then((ok) => ok && revoke.mutate(a))}
                      >
                        <Trash2 />
                      </Button>
                    </span>
                  </li>
                );
              })}
            </ul>
          </div>
        )}
      </div>
    </PanelCard>
  );
}

function ConnectCard({ onJob }: { onJob: (id: string) => void }) {
  const [token, setToken] = useState("");
  const [confirmText, setConfirmText] = useState("");
  const start = useMutation({
    mutationFn: () => api.post<{ job_id: string }>("/cluster/replica/connect", { token: token.trim(), confirm: confirmText }),
    onSuccess: (r) => onJob(r.job_id),
    onError: (e) => toast.error(err(e, "Could not start")),
  });
  return (
    <PanelCard title="Connect to a primary" description="Make this server a read-only copy of another server.">
      <form
        className="space-y-4"
        onSubmit={(e) => {
          e.preventDefault();
          start.mutate();
        }}
      >
        <div className="space-y-1.5">
          <Label htmlFor="tok">Pairing token from the primary</Label>
          <textarea
            id="tok"
            value={token}
            onChange={(e) => setToken(e.target.value)}
            rows={3}
            placeholder="mdbc1.…"
            required
            className="w-full rounded-lg border border-input bg-transparent px-2.5 py-2 font-mono text-xs outline-none focus-visible:border-ring focus-visible:ring-3 focus-visible:ring-ring/50 dark:bg-input/30"
          />
        </div>
        <p className="flex items-start gap-2 rounded-md border border-amber-500/30 bg-amber-500/5 px-3 py-2 text-[13px]">
          <TriangleAlert className="mt-0.5 size-4 shrink-0 text-amber-600" />
          <span>
            The primary&apos;s data is copied here. Databases with the same names on this server are <strong>replaced</strong>, this server becomes read-only, and its backup
            history starts a new folder.
          </span>
        </p>
        <div className="space-y-1.5">
          <Label htmlFor="cf">Type replicate to confirm</Label>
          <Input id="cf" value={confirmText} onChange={(e) => setConfirmText(e.target.value)} autoComplete="off" />
        </div>
        <Button type="submit" disabled={confirmText !== "replicate" || !token.trim() || start.isPending}>
          {start.isPending ? <Loader2 className="animate-spin" /> : <Plug />} Connect and copy data
        </Button>
      </form>
    </PanelCard>
  );
}

export default function ReplicationPage() {
  const qc = useQueryClient();
  const [job, setJob] = useState<string | null>(null);
  const { data: s } = useQuery({ queryKey: ["replication"], queryFn: () => api.get<Status>("/cluster/replication"), refetchInterval: 5000 });
  const refresh = () => qc.invalidateQueries({ queryKey: ["replication"] });

  if (!s) return <Skeleton className="h-64" />;
  const role = s.role;
  return (
    <>
      <PageHeader
        title="Replication"
        description="Keep a live, read-only copy of this database on another server."
        actions={<Badge variant={role === "standalone" ? "secondary" : "default"} className="capitalize">{role}</Badge>}
      />
      {s.error ? (
        <PanelCard title="MariaDB is not available">
          <p className="text-[13px] text-muted-foreground">{s.error}</p>
        </PanelCard>
      ) : role === "galera" ? (
        <PanelCard title="Part of a Galera cluster">
          <p className="text-[13px] text-muted-foreground">Replication settings are managed by the Galera cluster. Open Galera Cluster instead.</p>
        </PanelCard>
      ) : (
        <div className="grid max-w-3xl gap-4">
          {role === "replica" && s.replica && <ReplicaCard s={s} refresh={refresh} />}
          {role !== "replica" && <AddReplicaCard s={s} refresh={refresh} />}
          {role !== "replica" && role !== "primary" && <ConnectCard onJob={setJob} />}
          <PanelCard title="This server" bodyClassName="py-3">
            <dl className="grid gap-x-6 gap-y-1.5 text-[13px] sm:grid-cols-[auto_1fr]">
              <Row k="Server ID" v={s.server_id} />
              <Row k="Mode" v={s.read_only ? "Read-only" : "Read / write"} />
              <Row k="Binary log position" v={s.gtid_binlog_pos} />
            </dl>
          </PanelCard>
        </div>
      )}
      <JobDialog
        jobId={job}
        onClose={() => {
          setJob(null);
          refresh();
        }}
      />
    </>
  );
}
