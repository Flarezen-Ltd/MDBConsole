"use client";

import { useEffect, useState } from "react";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { toast } from "sonner";
import { Check, Loader2, ShieldAlert, Undo2 } from "lucide-react";
import { api, ApiError } from "@/lib/api";
import type { FwStatus } from "@/lib/types";
import { Button } from "@/components/ui/button";

/** Countdown for a risky change: keep it, or it is rolled back by the server. */
export function PendingBanner({ pending }: { pending: NonNullable<FwStatus["pending"]> }) {
  const qc = useQueryClient();
  const [deadline] = useState(() => Date.now() + pending.seconds_left * 1000);
  const [left, setLeft] = useState(pending.seconds_left);
  useEffect(() => {
    const t = setInterval(() => setLeft(Math.max(0, Math.round((deadline - Date.now()) / 1000))), 500);
    return () => clearInterval(t);
  }, [deadline]);

  const refresh = () => {
    qc.invalidateQueries({ queryKey: ["firewall"] });
    qc.invalidateQueries({ queryKey: ["firewall-mariadb"] });
  };
  const keep = useMutation({
    mutationFn: () => api.post("/firewall/confirm", { token: pending.token }),
    onSuccess: () => {
      toast.success("Change kept");
      refresh();
    },
    onError: (e) => {
      toast.error(e instanceof ApiError ? e.message : "Confirm failed");
      refresh();
    },
  });
  const revert = useMutation({
    mutationFn: () => api.post("/firewall/rollback", { token: pending.token }),
    onSuccess: () => {
      toast.success("Change reverted");
      refresh();
    },
    onError: (e) => toast.error(e instanceof ApiError ? e.message : "Revert failed"),
  });

  return (
    <div role="alert" className="mb-4 overflow-hidden rounded-lg border border-warning/50 bg-warning/10">
      <div className="flex flex-col gap-3 px-4 py-3 sm:flex-row sm:items-center">
        <ShieldAlert className="size-5 shrink-0 text-amber-600 dark:text-warning" />
        <div className="min-w-0 flex-1 text-[13px]">
          <p className="font-medium">Can you still reach the server? Confirm this change.</p>
          <p className="text-muted-foreground">
            “{pending.description}” affects SSH or panel access. If it isn&apos;t confirmed in <b className="tabular-nums text-foreground">{left}s</b> it is
            rolled back automatically — so a lock-out fixes itself.
          </p>
        </div>
        <div className="flex shrink-0 gap-2">
          <Button variant="outline" size="sm" disabled={revert.isPending || keep.isPending} onClick={() => revert.mutate()}>
            {revert.isPending ? <Loader2 className="animate-spin" /> : <Undo2 />} Revert now
          </Button>
          <Button size="sm" disabled={keep.isPending || revert.isPending} onClick={() => keep.mutate()}>
            {keep.isPending ? <Loader2 className="animate-spin" /> : <Check />} Keep changes
          </Button>
        </div>
      </div>
      <div className="h-1 bg-warning/20">
        <div className="h-full bg-warning transition-[width] duration-500" style={{ width: `${(100 * left) / 60}%` }} />
      </div>
    </div>
  );
}
