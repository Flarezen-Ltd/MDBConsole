"use client";

import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { toast } from "sonner";
import { Check, Download, Loader2, RefreshCw, ShieldCheck } from "lucide-react";
import { api, ApiError } from "@/lib/api";
import type { VersionInfo } from "@/lib/types";
import { cn } from "@/lib/utils";
import { PanelCard } from "@/components/panel/panel-card";
import { Button } from "@/components/ui/button";
import { Skeleton } from "@/components/ui/skeleton";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";

function eolLabel(eol: string | null) {
  if (!eol) return "Rolling release";
  return `Supported until ${new Date(eol).toLocaleDateString(undefined, { year: "numeric", month: "short" })}`;
}

export function VersionPicker({ osName, onStarted }: { osName: string; onStarted: (jobId: string) => void }) {
  const qc = useQueryClient();
  const [selected, setSelected] = useState<string | null>(null);
  const [confirmOpen, setConfirmOpen] = useState(false);

  const { data: versions, isLoading, isFetching, refetch } = useQuery({
    queryKey: ["mariadb-versions"],
    queryFn: () => api.get<VersionInfo[]>("/mariadb/versions"),
    staleTime: 10 * 60_000,
  });

  const current = selected ?? versions?.find((v) => v.recommended)?.id ?? null;
  const chosen = versions?.find((v) => v.id === current);

  const install = useMutation({
    mutationFn: (version: string) => api.post<{ job_id: string }>("/mariadb/install", { version }),
    onSuccess: ({ job_id }) => {
      setConfirmOpen(false);
      qc.invalidateQueries({ queryKey: ["mariadb-status"] });
      onStarted(job_id);
    },
    onError: (e) => toast.error(e instanceof ApiError ? e.message : "Failed to start installation"),
  });

  return (
    <PanelCard
      title="Choose a MariaDB version"
      description={`Official MariaDB repository · availability checked for ${osName}`}
      action={
        <Button variant="ghost" size="sm" onClick={() => api.get("/mariadb/versions?refresh=true").then(() => refetch())} disabled={isFetching}>
          <RefreshCw className={cn(isFetching && "animate-spin")} /> Refresh
        </Button>
      }
    >
      {isLoading ? (
        <div className="grid gap-3 sm:grid-cols-2 xl:grid-cols-3">
          {Array.from({ length: 6 }).map((_, i) => (
            <Skeleton key={i} className="h-[92px] rounded-lg" />
          ))}
        </div>
      ) : (
        <div role="radiogroup" className="grid gap-3 sm:grid-cols-2 xl:grid-cols-3">
          {versions?.map((v) => {
            const active = v.id === current;
            return (
              <button
                key={v.id}
                type="button"
                role="radio"
                aria-checked={active}
                disabled={!v.available}
                onClick={() => setSelected(v.id)}
                className={cn(
                  "relative rounded-lg border p-3.5 text-left transition-all",
                  v.available ? "hover:border-primary/50 hover:bg-muted/40" : "cursor-not-allowed opacity-55",
                  active && "border-primary bg-primary/[0.04] ring-1 ring-primary",
                )}
              >
                <div className="flex items-center gap-2">
                  <span className="text-base font-semibold tabular-nums">MariaDB {v.id}</span>
                  {v.lts && (
                    <span className="rounded border border-primary/30 bg-primary/10 px-1.5 py-px text-[10px] font-semibold tracking-wide text-primary">
                      LTS
                    </span>
                  )}
                  {v.status !== "Stable" && (
                    <span className="rounded border border-warning/40 bg-warning/10 px-1.5 py-px text-[10px] font-semibold text-amber-700 dark:text-warning">
                      {v.status}
                    </span>
                  )}
                  {active && (
                    <span className="ml-auto grid size-5 place-items-center rounded-full bg-primary text-primary-foreground">
                      <Check className="size-3" />
                    </span>
                  )}
                </div>
                <p className="mt-1 text-xs text-muted-foreground">
                  {v.latest ? `Latest ${v.latest}` : "—"} · {eolLabel(v.eol)}
                </p>
                <p className="mt-2 text-xs">
                  {!v.available ? (
                    <span className="text-muted-foreground">Not packaged for this OS</span>
                  ) : v.recommended ? (
                    <span className="inline-flex items-center gap-1 font-medium text-primary">
                      <ShieldCheck className="size-3.5" /> Recommended
                    </span>
                  ) : (
                    <span className="text-muted-foreground">{v.lts ? "Long-term support" : "Short-term rolling release"}</span>
                  )}
                </p>
              </button>
            );
          })}
        </div>
      )}

      <div className="mt-4 flex flex-col gap-3 border-t pt-4 sm:flex-row sm:items-center sm:justify-between">
        <p className="text-xs text-muted-foreground">
          Installs server, client, mariadb-backup and Galera. Binary log + GTID are enabled; port 3306 stays firewalled.
        </p>
        <Button disabled={!chosen?.available} onClick={() => setConfirmOpen(true)} className="shrink-0">
          <Download /> Install {chosen ? `MariaDB ${chosen.id}` : ""}
        </Button>
      </div>

      <Dialog open={confirmOpen} onOpenChange={setConfirmOpen}>
        <DialogContent>
          <DialogHeader>
            <DialogTitle>Install MariaDB {chosen?.id}?</DialogTitle>
            <DialogDescription>
              {chosen?.latest ? `Version ${chosen.latest} ` : ""}will be installed from the official MariaDB repository. The panel
              will write a Galera-ready base config, secure the installation and create its own admin account.
            </DialogDescription>
          </DialogHeader>
          <DialogFooter>
            <Button variant="outline" onClick={() => setConfirmOpen(false)}>
              Cancel
            </Button>
            <Button disabled={install.isPending || !chosen} onClick={() => chosen && install.mutate(chosen.id)}>
              {install.isPending && <Loader2 className="animate-spin" />} Start installation
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>
    </PanelCard>
  );
}
