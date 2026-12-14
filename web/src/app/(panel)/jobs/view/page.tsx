"use client";

import Link from "next/link";
import { Suspense } from "react";
import { useSearchParams } from "next/navigation";
import { useQuery } from "@tanstack/react-query";
import { ArrowLeft } from "lucide-react";
import { api } from "@/lib/api";
import type { Job } from "@/lib/types";
import { formatTime } from "@/lib/format";
import { PageHeader } from "@/components/panel/page-header";
import { JobConsole } from "@/components/panel/job-console";
import { Button } from "@/components/ui/button";
import { Skeleton } from "@/components/ui/skeleton";

function JobView() {
  const id = useSearchParams().get("id") ?? "";
  const { data: job, error } = useQuery({
    queryKey: ["job", id],
    queryFn: () => api.get<Job>(`/jobs/${encodeURIComponent(id)}`),
    enabled: !!id,
  });

  return (
    <>
      <PageHeader
        title="Job details"
        description={job ? `Started ${formatTime(job.started_at)} · ${job.kind}` : undefined}
        actions={
          <Button variant="outline" nativeButton={false} render={<Link href="/jobs" />}>
            <ArrowLeft /> All jobs
          </Button>
        }
      />
      {error ? (
        <p className="text-sm text-destructive">{(error as Error).message}</p>
      ) : job ? (
        <JobConsole key={job.id} job={job} />
      ) : (
        <Skeleton className="h-96 rounded-lg" />
      )}
    </>
  );
}

export default function JobViewPage() {
  return (
    <Suspense fallback={<Skeleton className="h-96 rounded-lg" />}>
      <JobView />
    </Suspense>
  );
}
