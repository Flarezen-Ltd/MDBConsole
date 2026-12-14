"use client";

import Link from "next/link";
import { useQuery } from "@tanstack/react-query";
import { ArrowRight, Clock, Cpu, Database, HardDrive, MemoryStick, Server } from "lucide-react";
import { api } from "@/lib/api";
import type { Job, SystemInfo } from "@/lib/types";
import { formatBytes, formatDuration, timeAgo } from "@/lib/format";
import { PageHeader } from "@/components/panel/page-header";
import { StatCard } from "@/components/panel/stat-card";
import { JobStatusBadge } from "@/components/panel/job-status";
import { Button } from "@/components/ui/button";
import { Skeleton } from "@/components/ui/skeleton";

export default function DashboardPage() {
  const { data: sys } = useQuery({
    queryKey: ["system-info"],
    queryFn: () => api.get<SystemInfo>("/system/info"),
    refetchInterval: 5_000,
  });
  const { data: jobs } = useQuery({ queryKey: ["jobs", 5], queryFn: () => api.get<Job[]>("/jobs?limit=5") });

  const memPct = sys ? (sys.mem_used / sys.mem_total) * 100 : 0;
  const diskPct = sys && sys.disk_total ? (sys.disk_used / sys.disk_total) * 100 : 0;

  return (
    <>
      <PageHeader
        title={sys ? `Hello from ${sys.hostname}` : "Dashboard"}
        description={sys ? `${sys.os.pretty_name} · ${sys.os.arch} · kernel ${sys.kernel}` : "Loading server details…"}
      />

      {/* Getting started banner */}
      <div className="relative mb-6 overflow-hidden rounded-2xl bg-brand-gradient p-6 text-white shadow-lg shadow-primary/20 sm:p-8">
        <div className="absolute inset-0 bg-grid opacity-25" />
        <div className="absolute -top-16 -right-10 size-64 rounded-full bg-white/10 blur-2xl" />
        <div className="relative flex flex-col gap-4 sm:flex-row sm:items-center sm:justify-between">
          <div className="flex items-start gap-4">
            <span className="grid size-12 shrink-0 place-items-center rounded-2xl bg-white/15 backdrop-blur">
              <Database className="size-6" />
            </span>
            <div>
              <h3 className="text-lg font-semibold">MariaDB is not installed yet</h3>
              <p className="text-sm text-white/80">
                Pick a version and install it with live progress. Database statistics appear here once it is running.
              </p>
            </div>
          </div>
          <Button
            render={<Link href="/mariadb" />}
            className="h-10 shrink-0 bg-white px-4 text-violet-700 hover:bg-white/90"
          >
            Install MariaDB <ArrowRight />
          </Button>
        </div>
      </div>

      <div className="grid gap-4 sm:grid-cols-2 xl:grid-cols-4">
        {sys ? (
          <>
            <StatCard
              label="CPU"
              value={`${sys.cpu_usage.toFixed(0)}%`}
              hint={`${sys.cpu_count} cores · load ${sys.load_avg.map((l) => l.toFixed(2)).join(" / ")}`}
              icon={Cpu}
              tone="violet"
              percent={sys.cpu_usage}
            />
            <StatCard
              label="Memory"
              value={formatBytes(sys.mem_used)}
              hint={`of ${formatBytes(sys.mem_total)} · swap ${formatBytes(sys.swap_used)}`}
              icon={MemoryStick}
              tone="sky"
              percent={memPct}
            />
            <StatCard
              label="Disk (/)"
              value={formatBytes(sys.disk_used)}
              hint={`of ${formatBytes(sys.disk_total)} · ${formatBytes(sys.disk_total - sys.disk_used)} free`}
              icon={HardDrive}
              tone="emerald"
              percent={diskPct}
            />
            <StatCard
              label="Uptime"
              value={formatDuration(sys.uptime_secs)}
              hint={`Panel v${sys.panel_version}`}
              icon={Clock}
              tone="amber"
            />
          </>
        ) : (
          Array.from({ length: 4 }).map((_, i) => <Skeleton key={i} className="h-32 rounded-2xl" />)
        )}
      </div>

      <div className="mt-6 grid gap-4 lg:grid-cols-3">
        <div className="rounded-2xl border bg-card p-5 shadow-sm lg:col-span-2">
          <div className="mb-4 flex items-center justify-between">
            <h3 className="font-semibold">Recent jobs</h3>
            <Button variant="ghost" size="sm" render={<Link href="/jobs" />}>
              View all <ArrowRight />
            </Button>
          </div>
          {jobs && jobs.length > 0 ? (
            <ul className="divide-y">
              {jobs.map((j) => (
                <li key={j.id}>
                  <Link href={`/jobs/view?id=${j.id}`} className="flex items-center justify-between gap-3 py-3 hover:opacity-80">
                    <div className="min-w-0">
                      <p className="truncate text-sm font-medium">{j.title}</p>
                      <p className="text-xs text-muted-foreground">{timeAgo(j.created_at)}</p>
                    </div>
                    <JobStatusBadge status={j.status} />
                  </Link>
                </li>
              ))}
            </ul>
          ) : (
            <p className="py-8 text-center text-sm text-muted-foreground">No jobs yet. Installs, backups and restores will show up here.</p>
          )}
        </div>
        <div className="rounded-2xl border bg-card p-5 shadow-sm">
          <h3 className="mb-4 font-semibold">Server</h3>
          {sys ? (
            <dl className="space-y-3 text-sm">
              {[
                ["Hostname", sys.hostname],
                ["OS", sys.os.pretty_name],
                ["Family", sys.os.family === "rhel" ? "RHEL / AlmaLinux" : sys.os.family === "debian" ? "Debian / Ubuntu" : "Unknown"],
                ["Architecture", sys.os.arch],
                ["Supported", sys.os.supported ? "Yes" : "No"],
              ].map(([k, v]) => (
                <div key={k} className="flex justify-between gap-4">
                  <dt className="text-muted-foreground">{k}</dt>
                  <dd className="truncate text-right font-medium">{v}</dd>
                </div>
              ))}
            </dl>
          ) : (
            <Skeleton className="h-32" />
          )}
          <div className="mt-4 flex items-center gap-2 rounded-xl bg-muted/60 p-3 text-xs text-muted-foreground">
            <Server className="size-4 shrink-0" />
            Galera-ready single node. Clustering arrives in a later phase.
          </div>
        </div>
      </div>
    </>
  );
}
