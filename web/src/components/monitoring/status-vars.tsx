"use client";

import { useMemo, useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { RefreshCw, Search } from "lucide-react";
import { api } from "@/lib/api";
import { cn } from "@/lib/utils";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Skeleton } from "@/components/ui/skeleton";

interface StatusVar {
  name: string;
  value: string;
}

export function StatusVariables() {
  const [q, setQ] = useState("");
  const { data, isLoading, isFetching, refetch } = useQuery({
    queryKey: ["global-status"],
    queryFn: () => api.get<StatusVar[]>("/mariadb/global-status"),
  });
  const rows = useMemo(() => {
    const needle = q.trim().toLowerCase();
    return (data ?? []).filter((v) => !needle || v.name.toLowerCase().includes(needle) || v.value.toLowerCase().includes(needle));
  }, [data, q]);

  return (
    <section className="rounded-lg border bg-card">
      <header className="flex flex-wrap items-center gap-3 border-b px-4 py-3">
        <div className="relative min-w-56 flex-1 sm:max-w-sm">
          <Search className="absolute top-1/2 left-2.5 size-3.5 -translate-y-1/2 text-muted-foreground" />
          <Input value={q} onChange={(e) => setQ(e.target.value)} placeholder="Filter e.g. innodb_buffer, com_select…" className="pl-8" />
        </div>
        <span className="text-xs text-muted-foreground">{data ? `${rows.length} of ${data.length}` : ""}</span>
        <Button variant="ghost" size="sm" className="ml-auto" onClick={() => refetch()} disabled={isFetching}>
          <RefreshCw className={cn(isFetching && "animate-spin")} /> Refresh
        </Button>
      </header>
      {isLoading ? (
        <Skeleton className="m-4 h-64" />
      ) : (
        <div className="max-h-[36rem] overflow-auto">
          <table className="w-full text-[13px]">
            <thead className="sticky top-0 bg-card">
              <tr className="border-b text-left text-xs text-muted-foreground">
                <th className="px-4 py-2 font-medium">Variable</th>
                <th className="px-4 py-2 text-right font-medium">Value</th>
              </tr>
            </thead>
            <tbody className="divide-y">
              {rows.map((v) => (
                <tr key={v.name} className="hover:bg-muted/40">
                  <td className="px-4 py-1.5 font-mono text-xs">{v.name}</td>
                  <td className="max-w-md truncate px-4 py-1.5 text-right font-mono text-xs tabular-nums" title={v.value}>
                    {v.value || <span className="text-muted-foreground">—</span>}
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )}
    </section>
  );
}

export function InnoDbStatus() {
  const { data, isFetching, refetch } = useQuery({
    queryKey: ["innodb-status"],
    queryFn: () => api.get<{ text: string }>("/mariadb/innodb-status"),
  });
  return (
    <section className="rounded-lg border bg-card">
      <header className="flex items-center gap-3 border-b px-4 py-3">
        <div className="min-w-0 flex-1">
          <h3 className="text-[13px] font-medium">InnoDB engine status</h3>
          <p className="text-xs text-muted-foreground">SHOW ENGINE INNODB STATUS</p>
        </div>
        <Button variant="ghost" size="sm" onClick={() => refetch()} disabled={isFetching}>
          <RefreshCw className={cn(isFetching && "animate-spin")} /> Refresh
        </Button>
      </header>
      <pre className="h-[36rem] overflow-auto rounded-b-lg bg-[oklch(0.17_0.008_165)] p-4 font-mono text-xs leading-relaxed whitespace-pre-wrap text-zinc-200">
        {data?.text ?? "Loading…"}
      </pre>
    </section>
  );
}
