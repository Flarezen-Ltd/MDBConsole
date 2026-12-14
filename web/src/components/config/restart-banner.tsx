"use client";

import { useMutation, useQueryClient } from "@tanstack/react-query";
import { toast } from "sonner";
import { Loader2, RotateCw } from "lucide-react";
import { api, ApiError } from "@/lib/api";
import { Button } from "@/components/ui/button";

/** Shown while config changes are waiting for a MariaDB restart. */
export function RestartBanner({ pending }: { pending: string[] }) {
  const qc = useQueryClient();
  const restart = useMutation({
    mutationFn: () => api.post("/mariadb/service", { action: "restart" }),
    onSuccess: () => {
      toast.success("MariaDB restarted — pending settings are now active");
      for (const k of ["mariadb-status", "config-variables", "config-recommendations"]) qc.invalidateQueries({ queryKey: [k] });
    },
    onError: (e) => toast.error(e instanceof ApiError ? e.message : "Restart failed"),
  });
  if (!pending.length) return null;
  return (
    <div className="mb-4 flex flex-col gap-3 rounded-lg border border-warning/40 bg-warning/10 px-4 py-3 sm:flex-row sm:items-center">
      <div className="min-w-0 flex-1 text-[13px]">
        <p className="font-medium">Restart required</p>
        <p className="truncate text-muted-foreground">
          {pending.length} saved setting{pending.length > 1 && "s"} take effect after a restart:{" "}
          <span className="font-mono">{pending.join(", ")}</span>
        </p>
      </div>
      <Button size="sm" disabled={restart.isPending} onClick={() => restart.mutate()} className="shrink-0">
        {restart.isPending ? <Loader2 className="animate-spin" /> : <RotateCw />} Restart MariaDB
      </Button>
    </div>
  );
}
