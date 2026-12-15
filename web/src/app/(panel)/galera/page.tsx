"use client";

import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { toast } from "sonner";
import { CheckCircle2, Copy, Loader2, LogOut, Network, Plug, TriangleAlert, XCircle } from "lucide-react";
import { api, ApiError } from "@/lib/api";
import { cn } from "@/lib/utils";
import { PageHeader } from "@/components/panel/page-header";
import { PanelCard } from "@/components/panel/panel-card";
import { JobDialog } from "@/components/panel/job-dialog";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { Skeleton } from "@/components/ui/skeleton";

interface Status {
  role: "standalone" | "primary" | "replica" | "galera";
  error?: string;
  enabled: boolean;
  cluster_name: string | null;
  nodes: string[];
  provider_available: boolean;
  wsrep: {
    ready: string | null;
    connected: string | null;
    cluster_status: string | null;
    cluster_size: string | null;
    local_state: string | null;
    incoming_addresses: string | null;
    conf_id: string | null;
    recv_queue: string | null;
    send_queue: string | null;
    flow_control_paused: string | null;
  };
  active_job: string | null;
  address_guess: string | null;
}

const err = (e: unknown, fallback: string) => (e instanceof ApiError ? e.message : fallback);

function ConfirmField({ word, value, onChange }: { word: string; value: string; onChange: (v: string) => void }) {
  return (
    <div className="space-y-1.5">
      <Label htmlFor={`c-${word}`}>Type {word} to confirm</Label>
      <Input id={`c-${word}`} value={value} onChange={(e) => onChange(e.target.value)} autoComplete="off" />
    </div>
  );
}

function ClusterStatus({ s }: { s: Status }) {
  const w = s.wsrep;
  const synced = w.local_state === "Synced" && w.cluster_status === "Primary";
  const size = Number(w.cluster_size ?? 0);
  return (
    <PanelCard
      title={s.cluster_name ?? "Galera cluster"}
      description="Every node accepts reads and writes; changes are applied on all nodes."
      action={<Badge variant={synced ? "default" : "destructive"}>{w.local_state ?? "Unknown"}</Badge>}
    >
      <div className="space-y-4">
        <div className="flex flex-wrap gap-x-6 gap-y-2 text-[13px]">
          <span className={cn("inline-flex items-center gap-1.5", w.cluster_status === "Primary" ? "text-emerald-700 dark:text-emerald-400" : "text-destructive")}>
            {w.cluster_status === "Primary" ? <CheckCircle2 className="size-4" /> : <XCircle className="size-4" />} {w.cluster_status ?? "—"} component
          </span>
          <span>
            Nodes in cluster <strong className="font-medium">{size}</strong>
          </span>
          <span>
            Receive queue <strong className="font-medium">{w.recv_queue ?? 0}</strong>
          </span>
          <span>
            Flow control paused <strong className="font-medium">{w.flow_control_paused ? `${(Number(w.flow_control_paused) * 100).toFixed(1)}%` : "—"}</strong>
          </span>
        </div>
        <div>
          <h3 className="mb-2 text-[13px] font-medium">Nodes</h3>
          <ul className="divide-y rounded-md border text-[13px]">
            {(w.incoming_addresses ? w.incoming_addresses.split(",") : s.nodes).map((n) => (
              <li key={n} className="flex items-center justify-between px-3 py-2">
                <span className="font-mono text-xs">{n}</span>
                <Badge variant="secondary">Member</Badge>
              </li>
            ))}
          </ul>
        </div>
        {size === 2 && (
          <p className="flex items-start gap-2 rounded-md border border-amber-500/30 bg-amber-500/5 px-3 py-2 text-[13px]">
            <TriangleAlert className="mt-0.5 size-4 shrink-0 text-amber-600" />
            <span>
              Two nodes have no tie-breaker: if the network between them breaks, both stop accepting writes to avoid diverging. Add a third node (or a Galera arbitrator) for automatic
              failover.
            </span>
          </p>
        )}
      </div>
    </PanelCard>
  );
}

function AddNodeCard({ s }: { s: Status }) {
  const [address, setAddress] = useState(s.address_guess ?? "");
  const [token, setToken] = useState<string | null>(null);
  const make = useMutation({
    mutationFn: () => api.post<{ token: string }>("/cluster/token", { purpose: "galera", address }),
    onSuccess: (r) => setToken(r.token),
    onError: (e) => toast.error(err(e, "Could not create the token")),
  });
  return (
    <PanelCard title="Add a node" description="Create a one-time token here and paste it on the server that should join.">
      <div className="space-y-4">
        <form
          className="flex flex-col gap-3 sm:flex-row sm:items-end"
          onSubmit={(e) => {
            e.preventDefault();
            make.mutate();
          }}
        >
          <div className="flex-1 space-y-1.5">
            <Label htmlFor="g-addr">This server&apos;s public address</Label>
            <Input id="g-addr" value={address} onChange={(e) => setAddress(e.target.value)} required />
          </div>
          <Button type="submit" disabled={make.isPending}>
            {make.isPending && <Loader2 className="animate-spin" />} Create token
          </Button>
        </form>
        {token && (
          <div className="space-y-2 rounded-md border bg-muted/40 p-3">
            <p className="text-xs text-muted-foreground">Valid for 1 hour, works once. The joining server&apos;s own data is moved aside and replaced by a copy of the cluster.</p>
            <code className="block max-h-24 overflow-auto font-mono text-xs break-all select-all">{token}</code>
            <Button size="sm" variant="outline" onClick={() => navigator.clipboard.writeText(token).then(() => toast.success("Copied"))}>
              <Copy /> Copy
            </Button>
          </div>
        )}
        <p className="text-xs text-muted-foreground">
          Cluster ports (3306, 4567, 4568, 4444) are opened only to the other nodes&apos; addresses. Cluster traffic is not encrypted; use a private network or VPN between
          nodes when you can.
        </p>
      </div>
    </PanelCard>
  );
}

export default function GaleraPage() {
  const qc = useQueryClient();
  const [job, setJob] = useState<string | null>(null);
  const { data: s } = useQuery({ queryKey: ["galera"], queryFn: () => api.get<Status>("/cluster/galera"), refetchInterval: 5000 });
  const refresh = () => qc.invalidateQueries({ queryKey: ["galera"] });

  const [name, setName] = useState("my-cluster");
  const [address, setAddress] = useState("");
  const [bootConfirm, setBootConfirm] = useState("");
  const [token, setToken] = useState("");
  const [joinConfirm, setJoinConfirm] = useState("");
  const [leaveConfirm, setLeaveConfirm] = useState("");
  const [recoverConfirm, setRecoverConfirm] = useState("");

  const onJob = { onSuccess: (r: { job_id: string }) => setJob(r.job_id), onError: (e: unknown) => toast.error(err(e, "Could not start")) };
  const bootstrap = useMutation({ mutationFn: () => api.post<{ job_id: string }>("/cluster/galera/bootstrap", { cluster_name: name, address: address || s?.address_guess, confirm: bootConfirm }), ...onJob });
  const join = useMutation({ mutationFn: () => api.post<{ job_id: string }>("/cluster/galera/join", { token: token.trim(), confirm: joinConfirm }), ...onJob });
  const leave = useMutation({ mutationFn: () => api.post<{ job_id: string }>("/cluster/galera/leave", { confirm: leaveConfirm }), ...onJob });
  const recover = useMutation({ mutationFn: () => api.post<{ job_id: string }>("/cluster/galera/recover", { confirm: recoverConfirm }), ...onJob });

  if (!s) return <Skeleton className="h-64" />;
  const inCluster = s.role === "galera";
  return (
    <>
      <PageHeader
        title="Galera cluster"
        description="Multi-master: several servers hold the same data and all accept writes."
        actions={<Badge variant={inCluster ? "default" : "secondary"}>{inCluster ? "In a cluster" : "Standalone"}</Badge>}
      />
      {s.error ? (
        <PanelCard title="MariaDB is not available">
          <p className="text-[13px] text-muted-foreground">{s.error}</p>
        </PanelCard>
      ) : s.role === "replica" || s.role === "primary" ? (
        <PanelCard title="Replication is set up on this server">
          <p className="text-[13px] text-muted-foreground">Remove the replication setup first (Replication page) before creating or joining a Galera cluster.</p>
        </PanelCard>
      ) : inCluster ? (
        <div className="grid max-w-3xl gap-4">
          <ClusterStatus s={s} />
          <AddNodeCard s={s} />
          <PanelCard title="Leave the cluster" description="This server keeps its data and runs on its own; the other nodes carry on.">
            <div className="flex flex-col gap-3 sm:flex-row sm:items-end">
              <div className="flex-1">
                <ConfirmField word="leave" value={leaveConfirm} onChange={setLeaveConfirm} />
              </div>
              <Button variant="destructive" disabled={leaveConfirm !== "leave" || leave.isPending} onClick={() => leave.mutate()}>
                <LogOut /> Leave cluster
              </Button>
            </div>
          </PanelCard>
          <PanelCard title="Recover after a full outage" description="Only when every node was down and none will start. Run it on the node that was stopped last.">
            <div className="flex flex-col gap-3 sm:flex-row sm:items-end">
              <div className="flex-1">
                <ConfirmField word="bootstrap" value={recoverConfirm} onChange={setRecoverConfirm} />
              </div>
              <Button variant="outline" disabled={recoverConfirm !== "bootstrap" || recover.isPending} onClick={() => recover.mutate()}>
                Restart cluster from this node
              </Button>
            </div>
          </PanelCard>
        </div>
      ) : (
        <div className="grid max-w-3xl gap-4">
          {!s.provider_available && (
            <p className="rounded-md border bg-muted/40 px-3 py-2 text-[13px] text-muted-foreground">The Galera packages will be installed automatically.</p>
          )}
          <PanelCard title="Create a new cluster" description="Make this server the first node. Its data becomes the cluster's data. MariaDB restarts briefly.">
            <form
              className="space-y-4"
              onSubmit={(e) => {
                e.preventDefault();
                bootstrap.mutate();
              }}
            >
              <div className="grid gap-3 sm:grid-cols-2">
                <div className="space-y-1.5">
                  <Label htmlFor="cn">Cluster name</Label>
                  <Input id="cn" value={name} onChange={(e) => setName(e.target.value)} required />
                </div>
                <div className="space-y-1.5">
                  <Label htmlFor="ca">This server&apos;s public address</Label>
                  <Input id="ca" value={address} onChange={(e) => setAddress(e.target.value)} placeholder={s.address_guess ?? "203.0.113.10"} />
                </div>
              </div>
              <ConfirmField word="bootstrap" value={bootConfirm} onChange={setBootConfirm} />
              <Button type="submit" disabled={bootConfirm !== "bootstrap" || bootstrap.isPending}>
                {bootstrap.isPending ? <Loader2 className="animate-spin" /> : <Network />} Create cluster
              </Button>
            </form>
          </PanelCard>
          <PanelCard title="Join an existing cluster" description="Get a token from a node that is already in the cluster.">
            <form
              className="space-y-4"
              onSubmit={(e) => {
                e.preventDefault();
                join.mutate();
              }}
            >
              <div className="space-y-1.5">
                <Label htmlFor="jt">Pairing token</Label>
                <textarea
                  id="jt"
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
                  This server&apos;s databases are <strong>replaced</strong> by a copy from the cluster. The current data is kept aside in a folder next to it and restored
                  automatically if joining fails.
                </span>
              </p>
              <ConfirmField word="join" value={joinConfirm} onChange={setJoinConfirm} />
              <Button type="submit" disabled={joinConfirm !== "join" || !token.trim() || join.isPending}>
                {join.isPending ? <Loader2 className="animate-spin" /> : <Plug />} Join cluster
              </Button>
            </form>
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
