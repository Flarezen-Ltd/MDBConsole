"use client";

import Link from "next/link";
import { Suspense, useMemo, useState } from "react";
import { useRouter, useSearchParams } from "next/navigation";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { toast } from "sonner";
import { AlertTriangle, ArrowLeft, KeyRound, Loader2, Settings2, Trash2, Users, Wrench } from "lucide-react";
import { api, ApiError } from "@/lib/api";
import type { Account, Database, DbTable } from "@/lib/types";
import { formatBytes, formatNumber } from "@/lib/format";
import { cn } from "@/lib/utils";
import { useCharsets } from "@/hooks/use-charsets";
import { PageHeader } from "@/components/panel/page-header";
import { PanelCard } from "@/components/panel/panel-card";
import { JobDialog } from "@/components/panel/job-dialog";
import { CharsetFields } from "@/components/databases/create-database";
import { presetLabel } from "@/components/users/privileges";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { NativeSelect } from "@/components/ui/native-select";
import { Skeleton } from "@/components/ui/skeleton";
import { Switch } from "@/components/ui/switch";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";

type Action = "optimize" | "analyze" | "check" | "repair" | "convert_engine";

const ACTIONS: { id: Action; label: string; hint: string }[] = [
  { id: "optimize", label: "Optimize", hint: "Rebuild to reclaim free space and defragment" },
  { id: "analyze", label: "Analyze", hint: "Refresh index statistics for the optimizer" },
  { id: "check", label: "Check", hint: "Check tables for errors" },
  { id: "repair", label: "Repair", hint: "Repair MyISAM/Aria tables" },
];

function fragPct(t: DbTable) {
  const total = t.data_bytes + t.index_bytes;
  return total > 0 ? (100 * t.free_bytes) / (total + t.free_bytes) : 0;
}

function AlterDialog({ db, open, onClose, onJob }: { db: Database; open: boolean; onClose: () => void; onJob: (id: string) => void }) {
  const qc = useQueryClient();
  const [charset, setCharset] = useState(db.charset);
  const [collation, setCollation] = useState(db.collation);
  const [convert, setConvert] = useState(false);
  const alter = useMutation({
    mutationFn: () => api.post<{ job_id: string | null }>(`/databases/${encodeURIComponent(db.name)}`, { charset, collation, convert_tables: convert }),
    onSuccess: (r) => {
      toast.success(`Default collation set to ${collation}`);
      qc.invalidateQueries({ queryKey: ["databases"] });
      onClose();
      if (r.job_id) onJob(r.job_id);
    },
    onError: (e) => toast.error(e instanceof ApiError ? e.message : "Failed"),
  });
  return (
    <Dialog open={open} onOpenChange={(o) => !o && onClose()}>
      <DialogContent>
        <DialogHeader>
          <DialogTitle>Change character set & collation</DialogTitle>
          <DialogDescription>Changes the default for new tables in {db.name}. Existing tables keep theirs unless converted.</DialogDescription>
        </DialogHeader>
        <CharsetFields
          charset={charset}
          collation={collation}
          onChange={(c, col) => {
            setCharset(c);
            setCollation(col);
          }}
        />
        <label className="flex items-start justify-between gap-4 rounded-md border p-3">
          <span>
            <span className="block text-[13px] font-medium">Also convert all existing tables</span>
            <span className="block text-xs text-muted-foreground">Rewrites every table (ALTER TABLE … CONVERT TO). Can take a long time and locks tables.</span>
          </span>
          <Switch checked={convert} onCheckedChange={setConvert} />
        </label>
        <DialogFooter>
          <Button variant="outline" onClick={onClose}>
            Cancel
          </Button>
          <Button disabled={alter.isPending} onClick={() => alter.mutate()}>
            {alter.isPending && <Loader2 className="animate-spin" />} Apply
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}

function DropDialog({ name, open, onClose }: { name: string; open: boolean; onClose: () => void }) {
  const router = useRouter();
  const qc = useQueryClient();
  const [confirm, setConfirm] = useState("");
  const drop = useMutation({
    mutationFn: () => api.post(`/databases/${encodeURIComponent(name)}/drop`, { confirm }),
    onSuccess: () => {
      toast.success(`Database ${name} deleted`);
      qc.invalidateQueries({ queryKey: ["databases"] });
      router.replace("/databases");
    },
    onError: (e) => toast.error(e instanceof ApiError ? e.message : "Failed"),
  });
  return (
    <Dialog open={open} onOpenChange={(o) => !o && onClose()}>
      <DialogContent>
        <DialogHeader>
          <DialogTitle>Delete database {name}?</DialogTitle>
          <DialogDescription>All tables and data in this database are permanently deleted. This cannot be undone — make sure you have a backup.</DialogDescription>
        </DialogHeader>
        <div className="space-y-1.5">
          <Label htmlFor="confirm-drop" className="text-[13px]">
            Type <code className="rounded bg-muted px-1 font-mono">{name}</code> to confirm
          </Label>
          <Input id="confirm-drop" value={confirm} onChange={(e) => setConfirm(e.target.value)} autoComplete="off" className="font-mono" />
        </div>
        <DialogFooter>
          <Button variant="outline" onClick={onClose}>
            Cancel
          </Button>
          <Button variant="destructive" disabled={confirm !== name || drop.isPending} onClick={() => drop.mutate()}>
            {drop.isPending && <Loader2 className="animate-spin" />} Delete database
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}

function EngineDialog({ count, open, onClose, onConfirm }: { count: number; open: boolean; onClose: () => void; onConfirm: (engine: string) => void }) {
  const { data: cs } = useCharsets();
  const [engine, setEngine] = useState("InnoDB");
  return (
    <Dialog open={open} onOpenChange={(o) => !o && onClose()}>
      <DialogContent>
        <DialogHeader>
          <DialogTitle>Convert storage engine</DialogTitle>
          <DialogDescription>Rebuilds {count} table(s) with the selected engine. Tables are locked while converting.</DialogDescription>
        </DialogHeader>
        <div className="space-y-1.5">
          <Label className="text-[13px]">Engine</Label>
          <NativeSelect value={engine} onChange={(e) => setEngine(e.target.value)}>
            {cs?.engines.map((e) => (
              <option key={e} value={e}>
                {e}
              </option>
            ))}
          </NativeSelect>
        </div>
        {engine !== "InnoDB" && (
          <p className="flex gap-2 rounded-md border border-warning/40 bg-warning/10 p-3 text-xs">
            <AlertTriangle className="size-4 shrink-0 text-amber-600 dark:text-warning" />
            Only InnoDB tables are replicated by Galera and are crash-safe with transactions. Converting away from InnoDB will break future clustering for these tables.
          </p>
        )}
        <DialogFooter>
          <Button variant="outline" onClick={onClose}>
            Cancel
          </Button>
          <Button onClick={() => onConfirm(engine)}>Convert to {engine}</Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}

function DatabaseView() {
  const name = useSearchParams().get("name") ?? "";
  const [selected, setSelected] = useState<Set<string>>(new Set());
  const [jobId, setJobId] = useState<string | null>(null);
  const [dialog, setDialog] = useState<"alter" | "drop" | "engine" | null>(null);

  const { data: dbs } = useQuery({ queryKey: ["databases"], queryFn: () => api.get<Database[]>("/databases") });
  const db = dbs?.find((d) => d.name === name);
  const { data: tables, isLoading, refetch } = useQuery({
    queryKey: ["tables", name],
    queryFn: () => api.get<DbTable[]>(`/databases/${encodeURIComponent(name)}/tables`),
    enabled: !!name,
  });
  const { data: users } = useQuery({ queryKey: ["users"], queryFn: () => api.get<Account[]>("/users") });
  const access = useMemo(
    () => (users ?? []).flatMap((u) => u.grants.filter((g) => g.database === name || g.database === "*").map((g) => ({ u, g }))).filter(({ u }) => !u.protected),
    [users, name],
  );

  const run = useMutation({
    mutationFn: (body: { action: string; engine?: string }) =>
      api.post<{ job_id: string }>(`/databases/${encodeURIComponent(name)}/tables/action`, { tables: [...selected], ...body }),
    onSuccess: (r) => {
      setDialog(null);
      setJobId(r.job_id);
    },
    onError: (e) => toast.error(e instanceof ApiError ? e.message : "Failed"),
  });

  const baseTables = (tables ?? []).filter((t) => t.kind === "table");
  const noPk = baseTables.filter((t) => !t.has_primary_key);
  const allSelected = baseTables.length > 0 && baseTables.every((t) => selected.has(t.name));
  const toggle = (n: string) =>
    setSelected((s) => {
      const next = new Set(s);
      if (next.has(n)) next.delete(n);
      else next.add(n);
      return next;
    });

  if (dbs && !db) {
    return (
      <div className="rounded-lg border bg-card p-8 text-center text-[13px]">
        Database <code className="font-mono">{name}</code> not found.{" "}
        <Link href="/databases" className="text-primary underline">
          Back to databases
        </Link>
      </div>
    );
  }

  return (
    <>
      <PageHeader
        title={name}
        description={db ? `${db.tables} tables · ${formatNumber(db.rows)} rows · ${formatBytes(db.data_bytes + db.index_bytes)} · ${db.collation}` : "Loading…"}
        actions={
          <>
            <Button variant="ghost" nativeButton={false} render={<Link href="/databases" />}>
              <ArrowLeft /> Databases
            </Button>
            {db && !db.system && (
              <>
                <Button variant="outline" onClick={() => setDialog("alter")}>
                  <Settings2 /> Collation
                </Button>
                <Button variant="destructive" onClick={() => setDialog("drop")}>
                  <Trash2 /> Delete
                </Button>
              </>
            )}
          </>
        }
      />

      {noPk.length > 0 && !db?.system && (
        <div className="mb-4 flex gap-3 rounded-lg border border-warning/40 bg-warning/10 px-4 py-3 text-[13px]">
          <KeyRound className="mt-0.5 size-4 shrink-0 text-amber-600 dark:text-warning" />
          <p>
            <b>{noPk.length}</b> table{noPk.length > 1 && "s"} without a primary key ({noPk.slice(0, 5).map((t) => t.name).join(", ")}
            {noPk.length > 5 && "…"}). Primary keys are required for reliable Galera replication and help performance.
          </p>
        </div>
      )}

      <div className="grid gap-4 xl:grid-cols-[minmax(0,1fr)_20rem]">
        <section className="min-w-0 rounded-lg border bg-card">
          <header className="flex flex-wrap items-center gap-2 border-b px-4 py-2.5">
            <h2 className="mr-auto text-sm font-medium">Tables</h2>
            {selected.size > 0 && !db?.system ? (
              <>
                <span className="text-xs text-muted-foreground">{selected.size} selected</span>
                {ACTIONS.map((a) => (
                  <Button key={a.id} variant="outline" size="sm" title={a.hint} disabled={run.isPending} onClick={() => run.mutate({ action: a.id })}>
                    {a.label}
                  </Button>
                ))}
                <Button variant="outline" size="sm" onClick={() => setDialog("engine")}>
                  <Wrench /> Engine
                </Button>
              </>
            ) : (
              <span className="text-xs text-muted-foreground">Select tables for maintenance</span>
            )}
          </header>
          {isLoading ? (
            <Skeleton className="m-4 h-40" />
          ) : !tables?.length ? (
            <p className="px-4 py-10 text-center text-[13px] text-muted-foreground">This database has no tables yet.</p>
          ) : (
            <div className="overflow-x-auto">
              <table className="w-full text-[13px]">
                <thead>
                  <tr className="border-b text-left text-xs text-muted-foreground">
                    <th className="w-10 pl-4">
                      <input
                        type="checkbox"
                        aria-label="Select all tables"
                        checked={allSelected}
                        disabled={db?.system}
                        onChange={() => setSelected(allSelected ? new Set() : new Set(baseTables.map((t) => t.name)))}
                        className="accent-[var(--primary)]"
                      />
                    </th>
                    <th className="px-3 py-2 font-medium">Table</th>
                    <th className="px-3 py-2 font-medium">Engine</th>
                    <th className="px-3 py-2 text-right font-medium">Rows</th>
                    <th className="px-3 py-2 text-right font-medium">Data</th>
                    <th className="px-3 py-2 text-right font-medium">Index</th>
                    <th className="px-3 py-2 text-right font-medium">Free</th>
                    <th className="px-3 py-2 pr-4 font-medium">Collation</th>
                  </tr>
                </thead>
                <tbody className="divide-y">
                  {tables.map((t) => {
                    const frag = fragPct(t);
                    return (
                      <tr key={t.name} className={cn("hover:bg-muted/40", selected.has(t.name) && "bg-primary/[0.04]")}>
                        <td className="pl-4">
                          {t.kind === "table" && (
                            <input
                              type="checkbox"
                              aria-label={`Select ${t.name}`}
                              checked={selected.has(t.name)}
                              disabled={db?.system}
                              onChange={() => toggle(t.name)}
                              className="accent-[var(--primary)]"
                            />
                          )}
                        </td>
                        <td className="px-3 py-2">
                          <span className="font-mono font-medium">{t.name}</span>
                          {t.kind === "view" && <span className="ml-2 rounded border px-1.5 py-px text-[10px] text-muted-foreground">view</span>}
                          {t.kind === "table" && !t.has_primary_key && (
                            <span className="ml-2 rounded border border-warning/40 bg-warning/10 px-1.5 py-px text-[10px] text-amber-700 dark:text-warning">no PK</span>
                          )}
                          {t.comment && <span className="block truncate text-xs text-muted-foreground">{t.comment}</span>}
                        </td>
                        <td className={cn("px-3 py-2", t.engine && t.engine !== "InnoDB" && "text-amber-700 dark:text-warning")}>{t.engine ?? "—"}</td>
                        <td className="px-3 py-2 text-right tabular-nums">{formatNumber(t.rows)}</td>
                        <td className="px-3 py-2 text-right tabular-nums">{formatBytes(t.data_bytes)}</td>
                        <td className="px-3 py-2 text-right tabular-nums">{formatBytes(t.index_bytes)}</td>
                        <td className={cn("px-3 py-2 text-right tabular-nums", frag > 20 && t.free_bytes > 10 * 2 ** 20 && "text-amber-700 dark:text-warning")} title={`${frag.toFixed(0)}% reclaimable`}>
                          {formatBytes(t.free_bytes)}
                        </td>
                        <td className="px-3 py-2 pr-4 font-mono text-xs text-muted-foreground">{t.collation ?? "—"}</td>
                      </tr>
                    );
                  })}
                </tbody>
              </table>
            </div>
          )}
        </section>

        <PanelCard
          title="Users with access"
          action={
            <Button variant="ghost" size="sm" nativeButton={false} render={<Link href="/users" />}>
              <Users /> Manage
            </Button>
          }
          bodyClassName="p-0"
        >
          {access.length === 0 ? (
            <p className="px-4 py-6 text-center text-xs text-muted-foreground">No users have been granted access to this database.</p>
          ) : (
            <ul className="divide-y">
              {access.map(({ u, g }) => (
                <li key={`${u.user}@${u.host}:${g.database}`} className="px-4 py-2.5">
                  <p className="truncate font-mono text-[13px]">
                    {u.user}
                    <span className="text-muted-foreground">@{u.host}</span>
                  </p>
                  <p className="truncate text-xs text-muted-foreground">
                    {g.database === "*" ? "Global · " : ""}
                    {presetLabel(g.privileges)}
                  </p>
                </li>
              ))}
            </ul>
          )}
        </PanelCard>
      </div>

      {db && <AlterDialog key={db.collation} db={db} open={dialog === "alter"} onClose={() => setDialog(null)} onJob={setJobId} />}
      <DropDialog name={name} open={dialog === "drop"} onClose={() => setDialog(null)} />
      <EngineDialog count={selected.size} open={dialog === "engine"} onClose={() => setDialog(null)} onConfirm={(engine) => run.mutate({ action: "convert_engine", engine })} />
      <JobDialog
        jobId={jobId}
        onClose={() => {
          setJobId(null);
          setSelected(new Set());
          refetch();
        }}
      />
    </>
  );
}

export default function DatabaseViewPage() {
  return (
    <Suspense fallback={<Skeleton className="h-96 rounded-lg" />}>
      <DatabaseView />
    </Suspense>
  );
}
