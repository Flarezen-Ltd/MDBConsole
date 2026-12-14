"use client";

import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { diffLines } from "diff";
import { toast } from "sonner";
import { History as HistoryIcon, Loader2, RotateCcw } from "lucide-react";
import { api, ApiError } from "@/lib/api";
import type { HistoryEntry } from "@/lib/types";
import { formatTime, timeAgo } from "@/lib/format";
import { cn } from "@/lib/utils";
import { Button } from "@/components/ui/button";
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

const CONTEXT = 3;

type DiffLine = { kind: "add" | "del" | "same"; text: string } | { kind: "gap"; count: number };

/** Line diff with unchanged runs collapsed to CONTEXT lines around each change. */
function buildLines(before: string, after: string): DiffLine[] {
  const flat: { kind: "add" | "del" | "same"; text: string }[] = [];
  for (const p of diffLines(before, after)) {
    const kind = p.added ? "add" : p.removed ? "del" : "same";
    for (const text of p.value.replace(/\n$/, "").split("\n")) flat.push({ kind, text });
  }
  const keep = flat.map(() => false);
  flat.forEach((l, i) => {
    if (l.kind !== "same") for (let j = Math.max(0, i - CONTEXT); j <= Math.min(flat.length - 1, i + CONTEXT); j++) keep[j] = true;
  });
  const out: DiffLine[] = [];
  let gap = 0;
  flat.forEach((l, i) => {
    if (keep[i]) {
      if (gap) out.push({ kind: "gap", count: gap });
      gap = 0;
      out.push(l);
    } else gap++;
  });
  if (gap) out.push({ kind: "gap", count: gap });
  return out;
}

function Diff({ before, after }: { before: string; after: string }) {
  const lines = buildLines(before, after);
  if (!lines.some((l) => l.kind === "add" || l.kind === "del")) {
    return <p className="rounded-md border bg-muted/30 p-4 text-[13px] text-muted-foreground">No textual changes.</p>;
  }
  return (
    <pre className="max-h-[28rem] overflow-auto rounded-md border bg-muted/30 py-2 font-mono text-xs leading-relaxed">
      {lines.map((l, i) =>
        l.kind === "gap" ? (
          <div key={i} className="my-1 border-y border-dashed bg-muted/50 px-3 py-0.5 text-[11px] text-muted-foreground select-none">
            ⋯ {l.count} unchanged line{l.count > 1 ? "s" : ""}
          </div>
        ) : (
          <div
            key={i}
            className={cn(
              "px-3 whitespace-pre-wrap",
              l.kind === "add" && "bg-emerald-500/10 text-emerald-700 dark:text-emerald-300",
              l.kind === "del" && "bg-rose-500/10 text-rose-700 line-through decoration-rose-400/50 dark:text-rose-300",
              l.kind === "same" && "text-muted-foreground",
            )}
          >
            <span className="mr-3 inline-block w-3 opacity-60 select-none">{l.kind === "add" ? "+" : l.kind === "del" ? "−" : " "}</span>
            {l.text}
          </div>
        ),
      )}
    </pre>
  );
}

function EntryDialog({ id, onClose }: { id: number; onClose: () => void }) {
  const qc = useQueryClient();
  const [restart, setRestart] = useState(true);
  const { data } = useQuery({ queryKey: ["config-history", id], queryFn: () => api.get<HistoryEntry>(`/config/history/${id}`) });
  const revert = useMutation({
    mutationFn: (mode: "undo" | "file") => api.post(`/config/history/${id}/revert`, { restart, mode }),
    onSuccess: (_d, mode) => {
      toast.success(`${mode === "undo" ? `Undid change #${id}` : `Restored file to before #${id}`}${restart ? " and restarted MariaDB" : ""}`);
      qc.invalidateQueries({ queryKey: ["config-history"] });
      qc.invalidateQueries({ queryKey: ["config-variables"] });
      qc.invalidateQueries({ queryKey: ["config-file"] });
      onClose();
    },
    onError: (e) => toast.error(e instanceof ApiError ? e.message : "Revert failed"),
  });
  return (
    <Dialog open onOpenChange={(o) => !o && onClose()}>
      <DialogContent className="sm:max-w-3xl">
        <DialogHeader>
          <DialogTitle>Change #{id}</DialogTitle>
          <DialogDescription>
            {data ? `${data.note ?? "Edit"} · ${data.path} · ${formatTime(data.ts)}` : "Loading…"}
          </DialogDescription>
        </DialogHeader>
        {data ? <Diff before={data.content_before ?? ""} after={data.content_after ?? ""} /> : <Skeleton className="h-64" />}
        <DialogFooter className="items-center sm:justify-between">
          <label className="flex items-center gap-2 text-xs text-muted-foreground">
            <Switch size="sm" checked={restart} onCheckedChange={setRestart} /> Restart MariaDB after reverting
          </label>
          <div className="flex flex-wrap gap-2">
            <Button
              variant="ghost"
              disabled={!data || revert.isPending}
              onClick={() => revert.mutate("file")}
              title="Replace the whole file with its content before this change (also discards later edits)"
            >
              {revert.isPending && revert.variables === "file" && <Loader2 className="animate-spin" />} Restore whole file
            </Button>
            <Button disabled={!data || revert.isPending} onClick={() => revert.mutate("undo")} title="Reverse only this change, keeping later edits">
              {revert.isPending && revert.variables === "undo" ? <Loader2 className="animate-spin" /> : <RotateCcw />} Undo this change
            </Button>
          </div>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}

export function ConfigHistory() {
  const [open, setOpen] = useState<number | null>(null);
  const { data, isLoading } = useQuery({ queryKey: ["config-history"], queryFn: () => api.get<HistoryEntry[]>("/config/history?limit=200") });

  if (isLoading) return <Skeleton className="h-72 rounded-lg" />;
  return (
    <section className="rounded-lg border bg-card">
      {!data?.length ? (
        <div className="flex flex-col items-center gap-2 px-4 py-12 text-center text-[13px] text-muted-foreground">
          <HistoryIcon className="size-6" />
          No configuration changes yet. Every edit made through the panel is recorded here.
        </div>
      ) : (
        <ul className="divide-y">
          {data.map((h) => {
            const rollback = h.note?.startsWith("Automatic rollback");
            return (
              <li key={h.id}>
                <button type="button" onClick={() => setOpen(h.id)} className="flex w-full items-center gap-3 px-4 py-2.5 text-left hover:bg-muted/40">
                  <span className="w-10 shrink-0 font-mono text-xs text-muted-foreground">#{h.id}</span>
                  <span className="min-w-0 flex-1">
                    <span className={cn("block truncate text-[13px] font-medium", rollback && "text-amber-700 dark:text-warning")}>{h.note ?? "Edit"}</span>
                    <span className="block truncate font-mono text-[11px] text-muted-foreground">{h.path}</span>
                  </span>
                  <span className="shrink-0 text-xs text-muted-foreground" title={formatTime(h.ts)}>
                    {timeAgo(h.ts)}
                  </span>
                </button>
              </li>
            );
          })}
        </ul>
      )}
      {open != null && <EntryDialog id={open} onClose={() => setOpen(null)} />}
    </section>
  );
}
