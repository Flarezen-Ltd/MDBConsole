"use client";

import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { toast } from "sonner";
import { AlertOctagon, AlertTriangle, CheckCircle2, Info, Loader2, Sparkles } from "lucide-react";
import { api, ApiError } from "@/lib/api";
import type { ChangeResult, Recommendation } from "@/lib/types";
import { cn } from "@/lib/utils";
import { Button } from "@/components/ui/button";
import { Skeleton } from "@/components/ui/skeleton";

const SEV = {
  critical: { icon: AlertOctagon, label: "Critical", cls: "text-destructive bg-destructive/10" },
  warning: { icon: AlertTriangle, label: "Warning", cls: "text-amber-700 bg-warning/15 dark:text-warning" },
  info: { icon: Info, label: "Suggestion", cls: "text-sky-700 bg-sky-500/10 dark:text-sky-400" },
} as const;

export function Recommendations() {
  const qc = useQueryClient();
  const { data, isLoading } = useQuery({
    queryKey: ["config-recommendations"],
    queryFn: () => api.get<Recommendation[]>("/config/recommendations"),
  });
  const apply = useMutation({
    mutationFn: (r: Recommendation) => api.post<ChangeResult[]>("/config/variables", { changes: [{ name: r.name, value: r.suggested }], persist: true }),
    onSuccess: ([res]) => {
      if (!res.ok) toast.error(`${res.name}: ${res.error}`);
      else if (res.restart_required) toast.warning(`${res.name} saved — restart MariaDB to apply`);
      else toast.success(`${res.name} applied and saved`);
      qc.invalidateQueries({ queryKey: ["config-recommendations"] });
      qc.invalidateQueries({ queryKey: ["config-variables"] });
      qc.invalidateQueries({ queryKey: ["mariadb-status"] });
    },
    onError: (e) => toast.error(e instanceof ApiError ? e.message : "Apply failed"),
  });

  if (isLoading) return <Skeleton className="h-60 rounded-lg" />;
  if (!data?.length) {
    return (
      <div className="flex flex-col items-center gap-2 rounded-lg border bg-card px-4 py-12 text-center">
        <CheckCircle2 className="size-7 text-primary" />
        <p className="text-sm font-medium">Configuration looks healthy</p>
        <p className="text-[13px] text-muted-foreground">No tuning suggestions for the current workload and hardware.</p>
      </div>
    );
  }
  return (
    <div className="space-y-3">
      <p className="flex items-center gap-2 text-[13px] text-muted-foreground">
        <Sparkles className="size-4 text-primary" /> Based on this server&apos;s RAM/CPU, current settings and runtime counters since the last restart.
      </p>
      {data.map((r, i) => {
        const s = SEV[r.severity];
        return (
          <section key={`${r.name}-${i}`} className="flex flex-col gap-3 rounded-lg border bg-card p-4 sm:flex-row sm:items-center">
            <span className={cn("grid size-9 shrink-0 place-items-center rounded-md", s.cls)}>
              <s.icon className="size-4.5" />
            </span>
            <div className="min-w-0 flex-1">
              <p className="flex flex-wrap items-center gap-2 text-[13px]">
                <code className="font-mono font-medium">{r.name}</code>
                <span className="font-mono text-muted-foreground">
                  {r.current} → <span className="font-medium text-primary">{r.suggested}</span>
                </span>
              </p>
              <p className="mt-0.5 text-[13px] text-muted-foreground">{r.reason}</p>
            </div>
            <Button variant="outline" size="sm" disabled={apply.isPending} onClick={() => apply.mutate(r)} className="shrink-0">
              {apply.isPending && apply.variables === r ? <Loader2 className="animate-spin" /> : null} Apply
            </Button>
          </section>
        );
      })}
    </div>
  );
}
