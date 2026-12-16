"use client";

import { useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { api } from "@/lib/api";
import { formatTime } from "@/lib/format";
import { cn } from "@/lib/utils";
import { PageHeader } from "@/components/panel/page-header";
import { Skeleton } from "@/components/ui/skeleton";
import { FileImport } from "@/components/import/file-import";
import { RemoteImport } from "@/components/import/remote-import";
import { ResultView, RunningImport } from "@/components/import/shared";
import type { ImportDetail, ImportOverview, ImportRow } from "@/components/import/types";

type Tab = "file" | "remote" | "history";

function History({ rows }: { rows: ImportRow[] }) {
  const [open, setOpen] = useState<string | null>(null);
  const { data: detail } = useQuery({ queryKey: ["import", open], queryFn: () => api.get<ImportDetail>(`/imports/${open}`), enabled: !!open });
  if (!rows.length) return <p className="text-[13px] text-muted-foreground">Nothing imported yet.</p>;
  return (
    <div className="space-y-2">
      {rows.map((r) => (
        <div key={r.id} className="rounded-md border">
          <button type="button" onClick={() => setOpen(open === r.id ? null : r.id)} className="flex w-full items-center gap-3 px-3 py-2 text-left text-[13px]">
            <span className="min-w-0 flex-1 truncate">{r.title}</span>
            <span className="text-xs text-muted-foreground">{formatTime(r.created_at)}</span>
            <span className={cn("text-xs font-medium", r.status === "success" && "text-emerald-600", r.status === "failed" && "text-destructive", r.status === "running" && "text-primary")}>{r.status}</span>
          </button>
          {open === r.id && (
            <div className="space-y-2 border-t p-3">
              {r.error && <p className="text-xs text-destructive">{r.error}</p>}
              {detail?.result ? <ResultView r={detail.result} /> : <p className="text-xs text-muted-foreground">No report.</p>}
            </div>
          )}
        </div>
      ))}
    </div>
  );
}

export default function ImportPage() {
  const [tab, setTab] = useState<Tab>("file");
  const [active, setActive] = useState<{ importId: string; jobId: string } | null>(null);
  const { data, isLoading } = useQuery({
    queryKey: ["imports"],
    queryFn: () => api.get<ImportOverview>("/imports"),
    refetchInterval: 8_000,
  });

  // an import already running (started from another tab or session)
  const running = data?.running_job ? data.imports.find((i) => i.job_id === data.running_job && i.status === "running") : undefined;
  const shown = active ?? (running?.job_id ? { importId: running.id, jobId: running.job_id } : null);

  return (
    <>
      <PageHeader title="Import & migrate" description="Bring an existing MySQL or MariaDB database here: upload a SQL file, or copy straight from a running server." />
      {isLoading || !data ? (
        <Skeleton className="h-96 rounded-lg" />
      ) : shown ? (
        <RunningImport key={shown.jobId} importId={shown.importId} jobId={shown.jobId} onDone={() => setActive(null)} />
      ) : (
        <>
          <div className="mb-5 flex gap-1 border-b text-[13px]">
            {([["file", "SQL file"], ["remote", "From a remote server"], ["history", "History"]] as const).map(([k, label]) => (
              <button key={k} type="button" onClick={() => setTab(k)} className={cn("-mb-px border-b-2 px-3 py-2", tab === k ? "border-primary font-medium" : "border-transparent text-muted-foreground hover:text-foreground")}>
                {label}
              </button>
            ))}
          </div>
          {tab === "file" && <FileImport overview={data} onStarted={(importId, jobId) => setActive({ importId, jobId })} />}
          {tab === "remote" && <RemoteImport overview={data} onStarted={(importId, jobId) => setActive({ importId, jobId })} />}
          {tab === "history" && <History rows={data.imports} />}
        </>
      )}
    </>
  );
}
