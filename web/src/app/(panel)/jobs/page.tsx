"use client";

import Link from "next/link";
import { useQuery } from "@tanstack/react-query";
import { ListChecks } from "lucide-react";
import { api } from "@/lib/api";
import type { Job } from "@/lib/types";
import { formatTime } from "@/lib/format";
import { PageHeader } from "@/components/panel/page-header";
import { JobStatusBadge } from "@/components/panel/job-status";
import { Skeleton } from "@/components/ui/skeleton";

function duration(j: Job) {
  if (!j.started_at) return "—";
  const end = j.finished_at ?? Date.now() / 1000;
  const s = Math.max(0, Math.round(end - j.started_at));
  return s < 60 ? `${s}s` : `${Math.floor(s / 60)}m ${s % 60}s`;
}

export default function JobsPage() {
  const { data: jobs, isLoading } = useQuery({
    queryKey: ["jobs", 200],
    queryFn: () => api.get<Job[]>("/jobs?limit=200"),
    refetchInterval: 5_000,
  });

  return (
    <>
      <PageHeader title="Jobs & Logs" description="Every install, backup and restore runs as a job with a full log." />
      <div className="overflow-hidden rounded-2xl border bg-card shadow-sm">
        {isLoading ? (
          <div className="space-y-2 p-4">
            {Array.from({ length: 5 }).map((_, i) => (
              <Skeleton key={i} className="h-12" />
            ))}
          </div>
        ) : !jobs?.length ? (
          <div className="flex flex-col items-center gap-3 p-12 text-center text-sm text-muted-foreground">
            <ListChecks className="size-8" />
            No jobs have run yet.
          </div>
        ) : (
          <ul className="divide-y">
            {jobs.map((j) => (
              <li key={j.id}>
                <Link
                  href={`/jobs/view?id=${j.id}`}
                  className="grid grid-cols-[1fr_auto] items-center gap-x-4 gap-y-1 px-4 py-3 transition-colors hover:bg-muted/50 sm:grid-cols-[1fr_10rem_6rem_7rem] sm:px-5"
                >
                  <div className="min-w-0">
                    <p className="truncate text-sm font-medium">{j.title}</p>
                    <p className="truncate text-xs text-muted-foreground">{j.kind}</p>
                  </div>
                  <span className="hidden text-xs text-muted-foreground sm:block">{formatTime(j.created_at)}</span>
                  <span className="hidden text-xs tabular-nums text-muted-foreground sm:block">{duration(j)}</span>
                  <JobStatusBadge status={j.status} className="justify-self-end" />
                </Link>
              </li>
            ))}
          </ul>
        )}
      </div>
    </>
  );
}
