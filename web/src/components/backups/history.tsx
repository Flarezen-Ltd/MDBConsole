"use client";

import Link from "next/link";
import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { toast } from "sonner";
import { CheckCircle2, History as HistoryIcon, Loader2, ScrollText, ShieldCheck, Trash2, XCircle } from "lucide-react";
import { JobDialog } from "@/components/panel/job-dialog";
import { api, ApiError } from "@/lib/api";
import type { BackupRow } from "@/lib/types";
import { formatBytes, formatTime, timeAgo } from "@/lib/format";
import { cn } from "@/lib/utils";
import { Button } from "@/components/ui/button";
import { Skeleton } from "@/components/ui/skeleton";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { useDestinations } from "./destinations";
import { KINDS } from "./schedules";

export function useHistory() {
  return useQuery({
    queryKey: ["backup-history"],
    queryFn: () => api.get<BackupRow[]>("/backups/history?limit=200"),
    refetchInterval: (q) => (q.state.data?.some((b) => b.status === "running") ? 5_000 : 30_000),
  });
}

function duration(b: BackupRow) {
  if (!b.finished_at) return "—";
  const s = b.finished_at - b.started_at;
  return s < 60 ? `${s}s` : `${Math.floor(s / 60)}m ${s % 60}s`;
}

export function History({ compact = false }: { compact?: boolean }) {
  const qc = useQueryClient();
  const { data, isLoading } = useHistory();
  const { data: dests } = useDestinations();
  const [toDelete, setToDelete] = useState<BackupRow | null>(null);
  const [verifyJob, setVerifyJob] = useState<string | null>(null);
  const verify = useMutation({
    mutationFn: (b: BackupRow) => api.post<{ job_id: string }>(`/backups/history/${b.id}/verify`),
    onSuccess: (r) => setVerifyJob(r.job_id),
    onError: (e) => toast.error(e instanceof ApiError ? e.message : "Verify failed to start"),
  });
  const del = useMutation({
    mutationFn: (b: BackupRow) => api.del(`/backups/history/${b.id}`),
    onSuccess: () => {
      toast.success("Backup deleted from storage");
      setToDelete(null);
      qc.invalidateQueries({ queryKey: ["backup-history"] });
    },
    onError: (e) => toast.error(e instanceof ApiError ? e.message : "Delete failed"),
  });
  const rows = (data ?? []).slice(0, compact ? 6 : undefined);

  if (isLoading) return <Skeleton className="h-40 rounded-lg" />;
  if (!rows.length) {
    return (
      <div className="flex flex-col items-center gap-2 rounded-lg border border-dashed bg-card px-4 py-10 text-center">
        <HistoryIcon className="size-6 text-muted-foreground" />
        <p className="text-[13px] text-muted-foreground">No full backups yet. Binary-log uploads are summarised separately.</p>
      </div>
    );
  }
  return (
    <section className="overflow-hidden rounded-lg border bg-card">
      <div className="overflow-x-auto">
        <table className="w-full text-[13px]">
          <thead>
            <tr className="border-b text-left text-xs text-muted-foreground">
              <th className="px-4 py-2 font-medium">Backup</th>
              <th className="px-3 py-2 font-medium">Started</th>
              <th className="px-3 py-2 text-right font-medium">Size</th>
              <th className="px-3 py-2 text-right font-medium">Duration</th>
              <th className="px-3 py-2 font-medium">Destination</th>
              <th className="px-3 py-2 pr-4" />
            </tr>
          </thead>
          <tbody className="divide-y">
            {rows.map((b) => {
              const k = KINDS.find((x) => x.id === b.kind);
              const dbs: string[] | null = b.databases ? JSON.parse(b.databases) : null;
              return (
                <tr key={b.id} className="hover:bg-muted/40">
                  <td className="px-4 py-2.5">
                    <div className="flex items-center gap-2">
                      {b.status === "success" ? (
                        <CheckCircle2 className="size-4 shrink-0 text-primary" />
                      ) : b.status === "failed" ? (
                        <XCircle className="size-4 shrink-0 text-destructive" />
                      ) : (
                        <Loader2 className="size-4 shrink-0 animate-spin text-sky-500" />
                      )}
                      <span className="font-medium">{k?.short ?? b.kind}</span>
                      <code className="font-mono text-[11px] text-muted-foreground">{b.id}</code>
                    </div>
                    {b.error ? (
                      <p className="mt-0.5 line-clamp-1 text-xs text-destructive" title={b.error}>
                        {b.error}
                      </p>
                    ) : (
                      dbs && <p className="mt-0.5 truncate text-xs text-muted-foreground">{dbs.length ? dbs.join(", ") : "no user databases"}</p>
                    )}
                  </td>
                  <td className={cn("px-3 py-2.5 whitespace-nowrap")} title={formatTime(b.started_at)}>
                    {timeAgo(b.started_at)}
                  </td>
                  <td className="px-3 py-2.5 text-right tabular-nums">{b.status === "success" ? formatBytes(b.size_bytes) : "—"}</td>
                  <td className="px-3 py-2.5 text-right tabular-nums">{duration(b)}</td>
                  <td className="max-w-40 truncate px-3 py-2.5 text-muted-foreground">{dests?.find((d) => d.id === b.destination_id)?.name ?? "—"}</td>
                  <td className="px-3 py-2.5 pr-4 text-right whitespace-nowrap">
                    {b.status === "success" && (
                      <Button
                        variant="ghost"
                        size="icon-xs"
                        aria-label="Verify backup"
                        title="Download, check checksums and decrypt"
                        disabled={verify.isPending}
                        onClick={() => verify.mutate(b)}
                      >
                        <ShieldCheck />
                      </Button>
                    )}
                    {b.job_id && (
                      <Button variant="ghost" size="icon-xs" aria-label="View log" nativeButton={false} render={<Link href={`/jobs/view?id=${b.job_id}`} />}>
                        <ScrollText />
                      </Button>
                    )}
                    {b.status !== "running" && (
                      <Button variant="ghost" size="icon-xs" aria-label="Delete backup" onClick={() => setToDelete(b)}>
                        <Trash2 />
                      </Button>
                    )}
                  </td>
                </tr>
              );
            })}
          </tbody>
        </table>
      </div>
      <JobDialog jobId={verifyJob} onClose={() => setVerifyJob(null)} />
      <Dialog open={!!toDelete} onOpenChange={(o) => !o && setToDelete(null)}>
        <DialogContent>
          <DialogHeader>
            <DialogTitle>Delete backup {toDelete?.id}?</DialogTitle>
            <DialogDescription>Its files are permanently removed from the bucket (unless the bucket keeps versions). This cannot be undone.</DialogDescription>
          </DialogHeader>
          <DialogFooter>
            <Button variant="outline" onClick={() => setToDelete(null)}>
              Cancel
            </Button>
            <Button variant="destructive" disabled={del.isPending} onClick={() => toDelete && del.mutate(toDelete)}>
              {del.isPending && <Loader2 className="animate-spin" />} Delete permanently
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>
    </section>
  );
}
