import { CheckCircle2, CircleSlash, Loader2, XCircle, Clock } from "lucide-react";
import { cn } from "@/lib/utils";
import type { JobStatus } from "@/lib/types";

const MAP: Record<JobStatus, { label: string; cls: string; icon: typeof Loader2 }> = {
  queued: { label: "Queued", cls: "bg-muted text-muted-foreground", icon: Clock },
  running: { label: "Running", cls: "bg-sky-500/15 text-sky-600 dark:text-sky-400", icon: Loader2 },
  success: { label: "Success", cls: "bg-emerald-500/15 text-emerald-600 dark:text-emerald-400", icon: CheckCircle2 },
  failed: { label: "Failed", cls: "bg-destructive/15 text-destructive", icon: XCircle },
  interrupted: { label: "Interrupted", cls: "bg-amber-500/15 text-amber-600 dark:text-amber-400", icon: CircleSlash },
};

export function JobStatusBadge({ status, className }: { status: JobStatus; className?: string }) {
  const { label, cls, icon: Icon } = MAP[status] ?? MAP.queued;
  return (
    <span className={cn("inline-flex items-center gap-1.5 rounded-full px-2.5 py-0.5 text-xs font-medium", cls, className)}>
      <Icon className={cn("size-3.5", status === "running" && "animate-spin")} />
      {label}
    </span>
  );
}
