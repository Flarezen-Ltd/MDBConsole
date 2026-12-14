"use client";

import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { toast } from "sonner";
import { Loader2, Pause, Play, XCircle } from "lucide-react";
import { api, ApiError } from "@/lib/api";
import type { Process } from "@/lib/types";
import { formatBytes, formatNumber } from "@/lib/format";
import { cn } from "@/lib/utils";
import { Button } from "@/components/ui/button";
import { Switch } from "@/components/ui/switch";
import { Skeleton } from "@/components/ui/skeleton";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";

function duration(ms: number) {
  if (ms < 1000) return `${ms.toFixed(0)} ms`;
  const s = ms / 1000;
  if (s < 60) return `${s.toFixed(1)} s`;
  return `${Math.floor(s / 60)}m ${Math.floor(s % 60)}s`;
}

export function Processes() {
  const qc = useQueryClient();
  const [live, setLive] = useState(true);
  const [showIdle, setShowIdle] = useState(false);
  const [target, setTarget] = useState<{ p: Process; connection: boolean } | null>(null);

  const { data, isLoading, error } = useQuery({
    queryKey: ["processlist"],
    queryFn: () => api.get<Process[]>("/mariadb/processlist"),
    refetchInterval: live ? 3_000 : false,
  });

  const kill = useMutation({
    mutationFn: (t: { p: Process; connection: boolean }) => api.post("/mariadb/kill", { id: t.p.id, connection: t.connection }),
    onSuccess: (_d, t) => {
      toast.success(`${t.connection ? "Connection" : "Query"} ${t.p.id} killed`);
      setTarget(null);
      qc.invalidateQueries({ queryKey: ["processlist"] });
    },
    onError: (e) => toast.error(e instanceof ApiError ? e.message : "Kill failed"),
  });

  const rows = (data ?? []).filter((p) => showIdle || (!p.internal && p.command !== "Sleep"));
  const hidden = (data?.length ?? 0) - rows.length;

  return (
    <section className="rounded-lg border bg-card">
      <header className="flex flex-wrap items-center gap-3 border-b px-4 py-3">
        <div className="min-w-0 flex-1">
          <h3 className="text-[13px] font-medium">Active processes</h3>
          <p className="text-xs text-muted-foreground">
            {data ? `${rows.length} shown${hidden ? ` · ${hidden} idle/internal hidden` : ""}` : "Loading…"}
          </p>
        </div>
        <label className="flex items-center gap-2 text-xs text-muted-foreground">
          <Switch checked={showIdle} onCheckedChange={setShowIdle} size="sm" />
          Show idle & internal
        </label>
        <Button variant="outline" size="sm" onClick={() => setLive((v) => !v)}>
          {live ? <Pause /> : <Play />} {live ? "Pause" : "Resume"}
        </Button>
      </header>

      {error ? (
        <p className="p-4 text-[13px] text-destructive">{(error as Error).message}</p>
      ) : isLoading ? (
        <div className="space-y-2 p-4">
          {Array.from({ length: 4 }).map((_, i) => (
            <Skeleton key={i} className="h-9" />
          ))}
        </div>
      ) : rows.length === 0 ? (
        <p className="px-4 py-10 text-center text-[13px] text-muted-foreground">No active queries right now.</p>
      ) : (
        <div className="overflow-x-auto">
          <table className="w-full text-[13px]">
            <thead>
              <tr className="border-b text-left text-xs text-muted-foreground">
                {["ID", "User", "Host", "Database", "Command", "Time", "State", "Query", ""].map((h) => (
                  <th key={h} className="px-3 py-2 font-medium whitespace-nowrap first:pl-4 last:pr-4">
                    {h}
                  </th>
                ))}
              </tr>
            </thead>
            <tbody className="divide-y">
              {rows.map((p) => (
                <tr key={p.id} className={cn("align-top hover:bg-muted/40", p.internal && "text-muted-foreground")}>
                  <td className="px-3 py-2 pl-4 font-mono text-xs tabular-nums">{p.id}</td>
                  <td className="px-3 py-2 whitespace-nowrap">{p.user}</td>
                  <td className="max-w-40 truncate px-3 py-2 text-muted-foreground">{p.host}</td>
                  <td className="px-3 py-2">{p.db ?? <span className="text-muted-foreground">—</span>}</td>
                  <td className="px-3 py-2">{p.command}</td>
                  <td
                    className={cn(
                      "px-3 py-2 whitespace-nowrap tabular-nums",
                      p.command !== "Sleep" && p.time_ms > 10_000 && "font-medium text-amber-700 dark:text-warning",
                    )}
                  >
                    {duration(p.time_ms)}
                  </td>
                  <td className="max-w-44 truncate px-3 py-2 text-muted-foreground">{p.state || "—"}</td>
                  <td className="min-w-64 px-3 py-2">
                    {p.info ? (
                      <code className="line-clamp-2 font-mono text-xs break-all" title={p.info}>
                        {p.info}
                      </code>
                    ) : (
                      <span className="text-muted-foreground">—</span>
                    )}
                    {p.examined_rows > 0 && (
                      <span className="mt-0.5 block text-[11px] text-muted-foreground">
                        {formatNumber(p.examined_rows)} rows examined · {formatBytes(p.memory_used)}
                      </span>
                    )}
                  </td>
                  <td className="px-3 py-2 pr-4 text-right whitespace-nowrap">
                    {!p.internal && (
                      <div className="inline-flex gap-1">
                        {p.info && (
                          <Button variant="ghost" size="xs" onClick={() => setTarget({ p, connection: false })}>
                            Kill query
                          </Button>
                        )}
                        <Button variant="ghost" size="xs" className="text-destructive" onClick={() => setTarget({ p, connection: true })}>
                          <XCircle /> Kill
                        </Button>
                      </div>
                    )}
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )}

      <Dialog open={!!target} onOpenChange={(o) => !o && setTarget(null)}>
        <DialogContent>
          <DialogHeader>
            <DialogTitle>{target?.connection ? "Kill connection" : "Kill query"} {target?.p.id}?</DialogTitle>
            <DialogDescription>
              {target?.connection
                ? `Disconnects ${target?.p.user}@${target?.p.host}. Any open transaction is rolled back.`
                : "Stops the running statement; the client stays connected."}
            </DialogDescription>
          </DialogHeader>
          {target?.p.info && (
            <pre className="max-h-40 overflow-auto rounded-md bg-muted p-3 font-mono text-xs whitespace-pre-wrap">{target.p.info}</pre>
          )}
          <DialogFooter>
            <Button variant="outline" onClick={() => setTarget(null)}>
              Cancel
            </Button>
            <Button variant="destructive" disabled={kill.isPending} onClick={() => target && kill.mutate(target)}>
              {kill.isPending && <Loader2 className="animate-spin" />} Kill
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>
    </section>
  );
}
