"use client";

import { useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { ArrowRight } from "lucide-react";
import { api } from "@/lib/api";
import type { Job, SystemInfo } from "@/lib/types";
import { useMariaDbStatus } from "@/hooks/use-mariadb";
import { PageHeader } from "@/components/panel/page-header";
import { JobConsole } from "@/components/panel/job-console";
import { VersionPicker } from "@/components/mariadb/version-picker";
import { ServerOverview, ServiceActions, ServiceBadge } from "@/components/mariadb/server-overview";
import { Button } from "@/components/ui/button";
import { Skeleton } from "@/components/ui/skeleton";

function JobWatcher({ jobId, onDone }: { jobId: string; onDone: () => void }) {
  const { data: job } = useQuery({
    queryKey: ["job", jobId],
    queryFn: () => api.get<Job>(`/jobs/${jobId}`),
    refetchInterval: (q) => (q.state.data?.status === "running" ? 3_000 : false),
  });
  if (!job) return <Skeleton className="h-96 rounded-lg" />;
  const finished = job.status !== "running" && job.status !== "queued";
  return (
    <div className="space-y-3">
      <JobConsole key={job.id} job={job} />
      {finished && (
        <div className="flex justify-end">
          <Button onClick={onDone}>
            Continue <ArrowRight />
          </Button>
        </div>
      )}
    </div>
  );
}

export default function MariaDbPage() {
  const qc = useQueryClient();
  const { data: status, isLoading } = useMariaDbStatus();
  const { data: sys } = useQuery({ queryKey: ["system-info"], queryFn: () => api.get<SystemInfo>("/system/info") });
  const [watching, setWatching] = useState<string | null>(null);
  const [dismissed, setDismissed] = useState<string | null>(null);
  // Pin a server-side running job so its result stays visible after it finishes.
  if (status?.active_job && watching === null && status.active_job !== dismissed) setWatching(status.active_job);
  const jobId = watching;

  const title = status?.installed && !jobId ? `MariaDB ${status.server?.version.split("-")[0] ?? status.version ?? ""}` : "MariaDB Server";
  const description = jobId
    ? "Live output of the MariaDB job."
    : status?.installed
      ? "Service control, server details and logs."
      : "Pick a version to install. Progress and logs are streamed live.";

  return (
    <>
      <PageHeader
        title={title}
        description={
          <span className="inline-flex items-center gap-2">
            {status?.installed && !jobId && <ServiceBadge state={status.service.active_state} />}
            {description}
          </span>
        }
        actions={status?.installed && !jobId ? <ServiceActions status={status} /> : undefined}
      />

      {isLoading || !status ? (
        <Skeleton className="h-80 rounded-lg" />
      ) : jobId ? (
        <JobWatcher
          jobId={jobId}
          onDone={() => {
            setDismissed(jobId);
            setWatching(null);
            qc.invalidateQueries({ queryKey: ["mariadb-status"] });
          }}
        />
      ) : status.installed ? (
        <ServerOverview status={status} onJob={setWatching} />
      ) : (
        <VersionPicker osName={sys?.os.pretty_name ?? "this server"} onStarted={setWatching} />
      )}
    </>
  );
}
