"use client";

import { useQuery } from "@tanstack/react-query";
import { api } from "@/lib/api";
import type { Job } from "@/lib/types";
import { JobConsole } from "./job-console";
import { Skeleton } from "@/components/ui/skeleton";
import { Dialog, DialogContent, DialogHeader, DialogTitle } from "@/components/ui/dialog";

/** Modal live view of a background job. */
export function JobDialog({ jobId, onClose }: { jobId: string | null; onClose: () => void }) {
  const { data: job } = useQuery({
    queryKey: ["job", jobId],
    queryFn: () => api.get<Job>(`/jobs/${jobId}`),
    enabled: !!jobId,
  });
  return (
    <Dialog open={!!jobId} onOpenChange={(o) => !o && onClose()}>
      <DialogContent className="sm:max-w-3xl">
        <DialogHeader className="sr-only">
          <DialogTitle>{job?.title ?? "Job"}</DialogTitle>
        </DialogHeader>
        {job ? <JobConsole key={job.id} job={job} className="border-0" /> : <Skeleton className="h-80" />}
      </DialogContent>
    </Dialog>
  );
}
