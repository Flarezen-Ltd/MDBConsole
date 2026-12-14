"use client";

import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { toast } from "sonner";
import { Eraser, Loader2, RefreshCw, Save } from "lucide-react";
import { api, ApiError } from "@/lib/api";
import type { SlowGroup, SlowReport, SlowSettings } from "@/lib/types";
import { formatBytes, formatNumber } from "@/lib/format";
import { cn } from "@/lib/utils";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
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

/** MariaDB writes "261214 18:05:36" (YYMMDD) or ISO timestamps. */
function slowTime(t: string | null) {
  if (!t) return "—";
  const m = t.match(/^(\d{2})(\d{2})(\d{2})\s+(\d{1,2}):(\d{2}):(\d{2})/);
  const d = m ? new Date(2000 + +m[1], +m[2] - 1, +m[3], +m[4], +m[5], +m[6]) : new Date(t);
  return Number.isNaN(d.getTime()) ? t : d.toLocaleString(undefined, { month: "short", day: "numeric", hour: "2-digit", minute: "2-digit", second: "2-digit" });
}

const secs = (n: number) => (n >= 100 ? `${n.toFixed(0)} s` : n >= 1 ? `${n.toFixed(2)} s` : `${(n * 1000).toFixed(0)} ms`);

function SettingsForm({ initial }: { initial: SlowSettings }) {
  const qc = useQueryClient();
  const [form, setForm] = useState(initial);
  const dirty =
    form.enabled !== initial.enabled ||
    form.long_query_time !== initial.long_query_time ||
    form.log_queries_not_using_indexes !== initial.log_queries_not_using_indexes;

  const save = useMutation({
    mutationFn: () => api.post<SlowSettings>("/mariadb/slowlog/settings", form),
    onSuccess: () => {
      toast.success("Slow log settings applied and saved");
      qc.invalidateQueries({ queryKey: ["slowlog"] });
    },
    onError: (e) => toast.error(e instanceof ApiError ? e.message : "Save failed"),
  });
  const clear = useMutation({
    mutationFn: () => api.post("/mariadb/slowlog/clear"),
    onSuccess: () => {
      toast.success("Slow log cleared");
      qc.invalidateQueries({ queryKey: ["slowlog"] });
    },
    onError: (e) => toast.error(e instanceof ApiError ? e.message : "Clear failed"),
  });

  return (
    <section className="rounded-lg border bg-card">
      <div className="grid gap-4 p-4 md:grid-cols-[1fr_1fr_1fr_auto] md:items-end">
        <label className="flex items-center justify-between gap-3 rounded-md border px-3 py-2">
          <span>
            <span className="block text-[13px] font-medium">Slow query log</span>
            <span className="block text-xs text-muted-foreground">Record statements above the threshold</span>
          </span>
          <Switch checked={form.enabled} onCheckedChange={(v) => setForm({ ...form, enabled: v })} />
        </label>
        <div className="space-y-1">
          <label htmlFor="lqt" className="text-xs text-muted-foreground">
            Threshold (long_query_time, seconds)
          </label>
          <Input
            id="lqt"
            type="number"
            min={0}
            max={3600}
            step={0.1}
            value={form.long_query_time}
            onChange={(e) => setForm({ ...form, long_query_time: Number(e.target.value) })}
          />
        </div>
        <label className="flex items-center justify-between gap-3 rounded-md border px-3 py-2">
          <span>
            <span className="block text-[13px] font-medium">Log full scans</span>
            <span className="block text-xs text-muted-foreground">Queries not using indexes</span>
          </span>
          <Switch
            checked={form.log_queries_not_using_indexes}
            onCheckedChange={(v) => setForm({ ...form, log_queries_not_using_indexes: v })}
          />
        </label>
        <Button disabled={!dirty || save.isPending} onClick={() => save.mutate()}>
          {save.isPending ? <Loader2 className="animate-spin" /> : <Save />} Apply
        </Button>
      </div>
      <div className="flex flex-wrap items-center gap-2 border-t px-4 py-2.5 text-xs text-muted-foreground">
        <code className="font-mono">{initial.file}</code>
        <span>· {formatBytes(initial.file_size)}</span>
        <Button variant="ghost" size="xs" className="ml-auto" disabled={clear.isPending} onClick={() => clear.mutate()}>
          <Eraser /> Clear log
        </Button>
      </div>
    </section>
  );
}

export function SlowQueries() {
  const [open, setOpen] = useState<SlowGroup | null>(null);
  const { data, isLoading, isFetching, refetch, error } = useQuery({
    queryKey: ["slowlog"],
    queryFn: () => api.get<SlowReport>("/mariadb/slowlog"),
  });

  if (error) return <p className="text-[13px] text-destructive">{(error as Error).message}</p>;
  if (isLoading || !data) return <Skeleton className="h-72 rounded-lg" />;
  const maxTotal = Math.max(...data.groups.map((g) => g.total_time), 0.0001);

  return (
    <div className="space-y-4">
      <SettingsForm key={JSON.stringify(data.settings)} initial={data.settings} />

      <section className="rounded-lg border bg-card">
        <header className="flex items-center gap-3 border-b px-4 py-3">
          <div className="min-w-0 flex-1">
            <h3 className="text-[13px] font-medium">Top slow queries</h3>
            <p className="text-xs text-muted-foreground">
              {data.total_entries} entries grouped into {data.groups.length} query patterns
              {data.truncated && " · analysing the most recent 16 MB"}
            </p>
          </div>
          <Button variant="ghost" size="sm" onClick={() => refetch()} disabled={isFetching}>
            <RefreshCw className={cn(isFetching && "animate-spin")} /> Refresh
          </Button>
        </header>
        {data.groups.length === 0 ? (
          <p className="px-4 py-10 text-center text-[13px] text-muted-foreground">
            No slow queries recorded{data.settings.enabled ? ` above ${data.settings.long_query_time}s` : " — the slow log is disabled"}.
          </p>
        ) : (
          <div className="overflow-x-auto">
            <table className="w-full text-[13px]">
              <thead>
                <tr className="border-b text-left text-xs text-muted-foreground">
                  <th className="px-3 py-2 pl-4 font-medium">Query pattern</th>
                  <th className="px-3 py-2 text-right font-medium">Count</th>
                  <th className="px-3 py-2 font-medium">Total time</th>
                  <th className="px-3 py-2 text-right font-medium">Avg</th>
                  <th className="px-3 py-2 text-right font-medium">Max</th>
                  <th className="px-3 py-2 text-right font-medium whitespace-nowrap">Rows examined</th>
                  <th className="px-3 py-2 pr-4 font-medium whitespace-nowrap">Last seen</th>
                </tr>
              </thead>
              <tbody className="divide-y">
                {data.groups.map((g) => (
                  <tr key={g.fingerprint} className="cursor-pointer hover:bg-muted/40" onClick={() => setOpen(g)}>
                    <td className="max-w-[28rem] px-3 py-2 pl-4">
                      <code className="line-clamp-2 font-mono text-xs break-all">{g.fingerprint}</code>
                      {g.db && <span className="text-[11px] text-muted-foreground">{g.db}</span>}
                    </td>
                    <td className="px-3 py-2 text-right tabular-nums">{formatNumber(g.count, 0)}</td>
                    <td className="w-40 px-3 py-2">
                      <div className="flex items-center gap-2">
                        <div className="h-1.5 flex-1 overflow-hidden rounded-full bg-muted">
                          <div className="h-full rounded-full bg-[var(--series-1)]" style={{ width: `${(100 * g.total_time) / maxTotal}%` }} />
                        </div>
                        <span className="w-14 text-right text-xs tabular-nums">{secs(g.total_time)}</span>
                      </div>
                    </td>
                    <td className="px-3 py-2 text-right tabular-nums">{secs(g.avg_time)}</td>
                    <td className="px-3 py-2 text-right tabular-nums">{secs(g.max_time)}</td>
                    <td className="px-3 py-2 text-right tabular-nums">{formatNumber(g.avg_rows_examined)}</td>
                    <td className="px-3 py-2 pr-4 text-xs whitespace-nowrap text-muted-foreground">{slowTime(g.last_seen)}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        )}
      </section>

      <Dialog open={!!open} onOpenChange={(o) => !o && setOpen(null)}>
        <DialogContent className="sm:max-w-2xl">
          <DialogHeader>
            <DialogTitle>Slow query details</DialogTitle>
            <DialogDescription>
              {open && `${open.count} executions · avg ${secs(open.avg_time)} · max ${secs(open.max_time)} · ${formatNumber(open.avg_rows_examined)} rows examined on average`}
            </DialogDescription>
          </DialogHeader>
          <p className="text-xs font-medium text-muted-foreground">Example statement</p>
          <pre className="max-h-72 overflow-auto rounded-md bg-muted p-3 font-mono text-xs whitespace-pre-wrap">{open?.sample}</pre>
          <DialogFooter>
            <Button
              variant="outline"
              onClick={() => {
                if (open) navigator.clipboard.writeText(open.sample).then(() => toast.success("Copied"));
              }}
            >
              Copy query
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>
    </div>
  );
}
