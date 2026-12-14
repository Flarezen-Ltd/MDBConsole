import { cn } from "@/lib/utils";
import type { JobStatus } from "@/lib/types";

const MAP: Record<JobStatus, { label: string; cls: string; dot: string }> = {
  queued: { label: "Queued", cls: "text-muted-foreground", dot: "bg-muted-foreground" },
  running: { label: "Running", cls: "text-sky-700 dark:text-sky-400", dot: "bg-sky-500 animate-pulse" },
  success: { label: "Success", cls: "text-emerald-700 dark:text-emerald-400", dot: "bg-success" },
  failed: { label: "Failed", cls: "text-destructive", dot: "bg-destructive" },
  interrupted: { label: "Interrupted", cls: "text-amber-700 dark:text-warning", dot: "bg-warning" },
};

export function JobStatusBadge({ status, className }: { status: JobStatus; className?: string }) {
  const { label, cls, dot } = MAP[status] ?? MAP.queued;
  return (
    <span className={cn("inline-flex items-center gap-1.5 rounded-md border bg-background px-2 py-0.5 text-xs font-medium", cls, className)}>
      <span className={cn("size-1.5 rounded-full", dot)} />
      {label}
    </span>
  );
}
