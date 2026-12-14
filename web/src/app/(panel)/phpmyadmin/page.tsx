"use client";

import Link from "next/link";
import { Suspense, useEffect, useRef, useState } from "react";
import { useSearchParams } from "next/navigation";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { toast } from "sonner";
import { AppWindow, ArrowUpRight, CheckCircle2, Download, KeyRound, Loader2, LogOut, RefreshCw, ShieldCheck, Trash2, XCircle } from "lucide-react";
import { api, ApiError } from "@/lib/api";
import type { Job } from "@/lib/types";
import { cn } from "@/lib/utils";
import { useMariaDbStatus } from "@/hooks/use-mariadb";
import { PageHeader } from "@/components/panel/page-header";
import { PanelCard } from "@/components/panel/panel-card";
import { JobConsole } from "@/components/panel/job-console";
import { Button } from "@/components/ui/button";
import { Skeleton } from "@/components/ui/skeleton";
import { Switch } from "@/components/ui/switch";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";

interface PmaStatus {
  installed: boolean;
  enabled: boolean;
  version: string | null;
  port: number | null;
  nginx_active: boolean;
  php_fpm_active: boolean;
  active_sessions: number;
  active_job: string | null;
}

function Health({ ok, label }: { ok: boolean; label: string }) {
  return (
    <span className={cn("inline-flex items-center gap-1.5 text-[13px]", ok ? "text-emerald-700 dark:text-emerald-400" : "text-destructive")}>
      {ok ? <CheckCircle2 className="size-4" /> : <XCircle className="size-4" />} {label}
    </span>
  );
}

async function openSso(newTab: boolean) {
  // Open the tab synchronously (popup blockers), then point it at the one-time URL.
  const w = newTab ? window.open("about:blank", "_blank") : null;
  try {
    const { url } = await api.post<{ url: string }>("/pma/sso");
    if (w) w.location.href = url;
    else window.location.href = url;
  } catch (e) {
    w?.close();
    toast.error(e instanceof ApiError ? e.message : "Could not sign in to phpMyAdmin");
  }
}

function JobPanel({ jobId, onDone }: { jobId: string; onDone: () => void }) {
  const { data: job } = useQuery({
    queryKey: ["job", jobId],
    queryFn: () => api.get<Job>(`/jobs/${jobId}`),
    refetchInterval: (q) => (q.state.data?.status === "running" ? 3_000 : false),
  });
  if (!job) return <Skeleton className="h-96 rounded-lg" />;
  return (
    <div className="space-y-3">
      <JobConsole key={job.id} job={job} />
      {job.status !== "running" && (
        <div className="flex justify-end">
          <Button onClick={onDone}>Continue</Button>
        </div>
      )}
    </div>
  );
}

function PhpMyAdmin() {
  const qc = useQueryClient();
  const sso = useSearchParams().get("sso") === "1";
  const { data: mdb } = useMariaDbStatus(15_000);
  const { data: st, isLoading } = useQuery({ queryKey: ["pma"], queryFn: () => api.get<PmaStatus>("/pma"), refetchInterval: 10_000 });
  const [watching, setWatching] = useState<string | null>(null);
  const [dismissed, setDismissed] = useState<string | null>(null);
  const [confirmRemove, setConfirmRemove] = useState(false);
  if (st?.active_job && watching === null && st.active_job !== dismissed) setWatching(st.active_job);

  // phpMyAdmin sends expired sessions to /phpmyadmin?sso=1 — sign straight back in.
  const ssoStarted = useRef(false);
  useEffect(() => {
    if (sso && st?.installed && st.enabled && !ssoStarted.current) {
      ssoStarted.current = true;
      openSso(false);
    }
  }, [sso, st]);

  const refresh = () => qc.invalidateQueries({ queryKey: ["pma"] });
  const startJob = useMutation({
    mutationFn: (path: string) => api.post<{ job_id: string }>(path),
    onSuccess: (r) => {
      setConfirmRemove(false);
      setWatching(r.job_id);
      refresh();
    },
    onError: (e) => toast.error(e instanceof ApiError ? e.message : "Failed"),
  });
  const toggle = useMutation({
    mutationFn: (enabled: boolean) => api.post("/pma/enabled", { enabled }),
    onSuccess: (_d, enabled) => {
      toast.success(enabled ? "phpMyAdmin enabled" : "phpMyAdmin disabled and all sessions signed out");
      refresh();
    },
    onError: (e) => toast.error(e instanceof ApiError ? e.message : "Failed"),
  });
  const signout = useMutation({
    mutationFn: () => api.post<{ removed: number }>("/pma/signout-all"),
    onSuccess: (r) => {
      toast.success(`Signed out ${r.removed} session account${r.removed === 1 ? "" : "s"}`);
      refresh();
    },
  });

  if (sso && st?.installed && st.enabled) {
    return (
      <div className="flex flex-col items-center gap-3 py-24 text-center">
        <Loader2 className="size-6 animate-spin text-primary" />
        <p className="text-[13px] text-muted-foreground">Signing you in to phpMyAdmin…</p>
      </div>
    );
  }

  return (
    <>
      <PageHeader
        title="phpMyAdmin"
        description={st?.version ? `phpMyAdmin ${st.version} · served through the panel, never exposed publicly` : "Browser-based database administration"}
        actions={
          st?.installed && st.enabled && !watching ? (
            <Button onClick={() => openSso(true)}>
              <AppWindow /> Open phpMyAdmin <ArrowUpRight />
            </Button>
          ) : undefined
        }
      />
      {isLoading || !st ? (
        <Skeleton className="h-64 rounded-lg" />
      ) : watching ? (
        <JobPanel
          jobId={watching}
          onDone={() => {
            setDismissed(watching);
            setWatching(null);
            refresh();
          }}
        />
      ) : !st.installed ? (
        <section className="rounded-lg border bg-card">
          <div className="grid gap-6 p-6 md:grid-cols-[1fr_auto] md:items-center">
            <div className="space-y-3">
              <h2 className="text-base font-semibold">Install phpMyAdmin</h2>
              <ul className="space-y-1.5 text-[13px] text-muted-foreground">
                <li className="flex gap-2">
                  <ShieldCheck className="size-4 shrink-0 text-primary" /> Runs on nginx + PHP bound to 127.0.0.1 — only reachable through this panel&apos;s login.
                </li>
                <li className="flex gap-2">
                  <KeyRound className="size-4 shrink-0 text-primary" /> One-click sign-on with a temporary account per login (expires after 12 hours).
                </li>
                <li className="flex gap-2">
                  <Download className="size-4 shrink-0 text-primary" /> Official release from phpmyadmin.net, checksum-verified.
                </li>
              </ul>
            </div>
            <Button disabled={!mdb?.installed || startJob.isPending} onClick={() => startJob.mutate("/pma/install")}>
              {startJob.isPending ? <Loader2 className="animate-spin" /> : <Download />} Install phpMyAdmin
            </Button>
          </div>
          {!mdb?.installed && (
            <p className="border-t px-6 py-3 text-xs text-muted-foreground">
              Install MariaDB first on the{" "}
              <Link href="/mariadb" className="text-primary underline">
                MariaDB Server
              </Link>{" "}
              page.
            </p>
          )}
        </section>
      ) : (
        <div className="grid gap-4 lg:grid-cols-3">
          <PanelCard title="Access" className="lg:col-span-2">
            <div className="space-y-4">
              <div className="flex flex-col gap-3 rounded-md border p-4 sm:flex-row sm:items-center">
                <span className="grid size-10 shrink-0 place-items-center rounded-md bg-primary/10 text-primary">
                  <AppWindow className="size-5" />
                </span>
                <div className="min-w-0 flex-1">
                  <p className="text-sm font-medium">One-click sign-on</p>
                  <p className="text-[13px] text-muted-foreground">Opens phpMyAdmin as a database administrator — no password needed.</p>
                </div>
                <Button disabled={!st.enabled} onClick={() => openSso(true)}>
                  Open <ArrowUpRight />
                </Button>
              </div>
              <div className="flex flex-col gap-3 rounded-md border p-4 sm:flex-row sm:items-center">
                <span className="grid size-10 shrink-0 place-items-center rounded-md bg-muted text-muted-foreground">
                  <KeyRound className="size-5" />
                </span>
                <div className="min-w-0 flex-1">
                  <p className="text-sm font-medium">Log in as a specific database user</p>
                  <p className="text-[13px] text-muted-foreground">See exactly what an application account can access, using its own password.</p>
                </div>
                <Button variant="outline" disabled={!st.enabled} nativeButton={false} render={<a href="/pma/index.php?server=2" target="_blank" rel="noopener" />}>
                  Open login <ArrowUpRight />
                </Button>
              </div>
            </div>
          </PanelCard>
          <PanelCard title="Status">
            <div className="space-y-3">
              <label className="flex items-center justify-between gap-3">
                <span className="text-[13px] font-medium">Enabled</span>
                <Switch checked={st.enabled} disabled={toggle.isPending} onCheckedChange={(v) => toggle.mutate(v)} />
              </label>
              <div className="flex flex-col gap-1.5 border-t pt-3">
                <Health ok={st.nginx_active} label="nginx" />
                <Health ok={st.php_fpm_active} label="php-fpm" />
              </div>
              <div className="flex items-center justify-between border-t pt-3 text-[13px]">
                <span className="text-muted-foreground">Sign-on accounts</span>
                <span className="font-medium tabular-nums">{st.active_sessions}</span>
              </div>
              <div className="flex flex-wrap gap-2 border-t pt-3">
                <Button variant="outline" size="sm" disabled={signout.isPending || st.active_sessions === 0} onClick={() => signout.mutate()}>
                  <LogOut /> Sign out all
                </Button>
                <Button variant="outline" size="sm" disabled={startJob.isPending} onClick={() => startJob.mutate("/pma/install")}>
                  <RefreshCw /> Reinstall
                </Button>
                <Button variant="ghost" size="sm" className="text-destructive" onClick={() => setConfirmRemove(true)}>
                  <Trash2 /> Remove
                </Button>
              </div>
            </div>
          </PanelCard>
        </div>
      )}

      <Dialog open={confirmRemove} onOpenChange={setConfirmRemove}>
        <DialogContent>
          <DialogHeader>
            <DialogTitle>Remove phpMyAdmin?</DialogTitle>
            <DialogDescription>Deletes phpMyAdmin and its nginx site and signs everyone out. Databases are not affected. nginx and PHP stay installed.</DialogDescription>
          </DialogHeader>
          <DialogFooter>
            <Button variant="outline" onClick={() => setConfirmRemove(false)}>
              Cancel
            </Button>
            <Button variant="destructive" disabled={startJob.isPending} onClick={() => startJob.mutate("/pma/remove")}>
              Remove phpMyAdmin
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>
    </>
  );
}

export default function PhpMyAdminPage() {
  return (
    <Suspense fallback={<Skeleton className="h-64 rounded-lg" />}>
      <PhpMyAdmin />
    </Suspense>
  );
}
