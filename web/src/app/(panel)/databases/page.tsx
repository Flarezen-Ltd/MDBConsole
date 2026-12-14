"use client";

import Link from "next/link";
import { useMemo, useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { Boxes, ChevronRight, Database as DbIcon, Search } from "lucide-react";
import { api } from "@/lib/api";
import type { Database } from "@/lib/types";
import { formatBytes, formatNumber } from "@/lib/format";
import { useMariaDbStatus } from "@/hooks/use-mariadb";
import { PageHeader } from "@/components/panel/page-header";
import { StatCard } from "@/components/panel/stat-card";
import { CreateDatabase } from "@/components/databases/create-database";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Skeleton } from "@/components/ui/skeleton";
import { Switch } from "@/components/ui/switch";

export default function DatabasesPage() {
  const { data: status } = useMariaDbStatus(15_000);
  const running = status?.service.active_state === "active";
  const [q, setQ] = useState("");
  const [showSystem, setShowSystem] = useState(false);
  const { data, isLoading, error } = useQuery({
    queryKey: ["databases"],
    queryFn: () => api.get<Database[]>("/databases"),
    enabled: running,
  });

  const user = useMemo(() => (data ?? []).filter((d) => !d.system), [data]);
  const rows = useMemo(
    () => (data ?? []).filter((d) => (showSystem || !d.system) && d.name.toLowerCase().includes(q.trim().toLowerCase())),
    [data, q, showSystem],
  );
  const totalSize = user.reduce((s, d) => s + d.data_bytes + d.index_bytes, 0);

  return (
    <>
      <PageHeader title="Databases" description="Create databases, set collations and maintain tables." actions={running ? <CreateDatabase /> : undefined} />
      {status && !running ? (
        <div className="flex flex-col items-center gap-3 rounded-lg border bg-card px-4 py-14 text-center">
          <DbIcon className="size-6 text-muted-foreground" />
          <p className="text-sm font-medium">{status.installed ? "MariaDB is not running" : "MariaDB is not installed"}</p>
          <Button nativeButton={false} render={<Link href="/mariadb" />}>
            Go to MariaDB Server
          </Button>
        </div>
      ) : (
        <>
          <div className="mb-4 grid gap-4 sm:grid-cols-3">
            <StatCard label="Databases" value={data ? user.length : "—"} hint="Excluding system schemas" icon={Boxes} />
            <StatCard label="Tables" value={data ? formatNumber(user.reduce((s, d) => s + d.tables, 0), 0) : "—"} hint={data ? `${formatNumber(user.reduce((s, d) => s + d.rows, 0))} rows (estimated)` : undefined} icon={DbIcon} />
            <StatCard label="Size on disk" value={data ? formatBytes(totalSize) : "—"} hint={data ? `${formatBytes(user.reduce((s, d) => s + d.index_bytes, 0))} in indexes` : undefined} icon={DbIcon} />
          </div>

          <section className="rounded-lg border bg-card">
            <header className="flex flex-wrap items-center gap-3 border-b px-4 py-3">
              <div className="relative min-w-52 flex-1 sm:max-w-xs">
                <Search className="absolute top-1/2 left-2.5 size-3.5 -translate-y-1/2 text-muted-foreground" />
                <Input value={q} onChange={(e) => setQ(e.target.value)} placeholder="Filter databases…" className="pl-8" />
              </div>
              <label className="ml-auto flex items-center gap-2 text-xs text-muted-foreground">
                <Switch size="sm" checked={showSystem} onCheckedChange={setShowSystem} /> Show system databases
              </label>
            </header>
            {error ? (
              <p className="p-4 text-[13px] text-destructive">{(error as Error).message}</p>
            ) : isLoading || !data ? (
              <div className="space-y-2 p-4">
                {Array.from({ length: 3 }).map((_, i) => (
                  <Skeleton key={i} className="h-12" />
                ))}
              </div>
            ) : rows.length === 0 ? (
              <div className="flex flex-col items-center gap-2 px-4 py-12 text-center">
                <p className="text-[13px] font-medium">{q ? "No databases match" : "No databases yet"}</p>
                {!q && <p className="text-xs text-muted-foreground">Create your first database to get started.</p>}
              </div>
            ) : (
              <div className="overflow-x-auto">
                <table className="w-full text-[13px]">
                  <thead>
                    <tr className="border-b text-left text-xs text-muted-foreground">
                      <th className="px-4 py-2 font-medium">Name</th>
                      <th className="px-3 py-2 text-right font-medium">Tables</th>
                      <th className="px-3 py-2 text-right font-medium">Rows</th>
                      <th className="px-3 py-2 text-right font-medium">Size</th>
                      <th className="px-3 py-2 font-medium">Collation</th>
                      <th className="w-8" />
                    </tr>
                  </thead>
                  <tbody className="divide-y">
                    {rows.map((d) => (
                      <tr key={d.name} className="group hover:bg-muted/40">
                        <td className="px-4 py-2.5">
                          <Link href={`/databases/view?name=${encodeURIComponent(d.name)}`} className="flex items-center gap-2.5 font-medium">
                            <span className="grid size-7 place-items-center rounded-md bg-primary/10 text-primary">
                              <DbIcon className="size-3.5" />
                            </span>
                            <span className="font-mono">{d.name}</span>
                            {d.system && <span className="rounded border px-1.5 py-px text-[10px] font-normal text-muted-foreground">system</span>}
                          </Link>
                        </td>
                        <td className="px-3 py-2.5 text-right tabular-nums">
                          {d.tables}
                          {d.views > 0 && <span className="text-muted-foreground"> +{d.views}v</span>}
                        </td>
                        <td className="px-3 py-2.5 text-right tabular-nums">{formatNumber(d.rows)}</td>
                        <td className="px-3 py-2.5 text-right tabular-nums">{formatBytes(d.data_bytes + d.index_bytes)}</td>
                        <td className="px-3 py-2.5 font-mono text-xs text-muted-foreground">{d.collation}</td>
                        <td className="pr-3">
                          <Link href={`/databases/view?name=${encodeURIComponent(d.name)}`} aria-label={`Open ${d.name}`}>
                            <ChevronRight className="size-4 text-muted-foreground opacity-0 transition-opacity group-hover:opacity-100" />
                          </Link>
                        </td>
                      </tr>
                    ))}
                  </tbody>
                </table>
              </div>
            )}
          </section>
        </>
      )}
    </>
  );
}
