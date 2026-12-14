"use client";

import Link from "next/link";
import { useQuery } from "@tanstack/react-query";
import { ArrowRight, ArrowUpRight, Check, Circle, Clock, Cpu, Database, HardDrive, MemoryStick } from "lucide-react";
import { useMariaDbStatus } from "@/hooks/use-mariadb";
import { useMetrics } from "@/hooks/use-metrics";
import { TimeChart } from "@/components/monitoring/time-chart";

import { ServiceBadge } from "@/components/mariadb/server-overview";
import type { MariaDbStatus } from "@/lib/types";
import { api } from "@/lib/api";
import type { Job, SystemInfo } from "@/lib/types";
import { formatBytes, formatDuration, formatNumber, timeAgo } from "@/lib/format";
import { PageHeader } from "@/components/panel/page-header";
import { PanelCard } from "@/components/panel/panel-card";
import { StatCard } from "@/components/panel/stat-card";
import { JobStatusBadge } from "@/components/panel/job-status";
import { Button } from "@/components/ui/button";
import { Skeleton } from "@/components/ui/skeleton";

const SETUP_STEPS = [
  { label: "Install MariaDB", desc: "Choose a version and install", href: "/mariadb" },
  { label: "Review firewall", desc: "Allow only trusted IPs on 3306", href: "/firewall" },
  { label: "Create a database & user", desc: "With host-level access rules", href: "/databases" },
  { label: "Connect S3 storage", desc: "Destination for encrypted backups", href: "/backups" },
  { label: "Schedule backups", desc: "Full + incremental, your timing", href: "/backups" },
];

function MariaDbCallout({ status }: { status?: MariaDbStatus }) {
  if (!status) return <Skeleton className="mb-5 h-[74px] rounded-lg" />;
  const job = status.active_job;
  const s = status.server;
  const installed = status.installed;
  return (
    <div className="relative mb-5 overflow-hidden rounded-lg border bg-card">
      <div className="absolute inset-y-0 left-0 w-1 bg-brand" />
      <div className="flex flex-col gap-4 p-4 pl-5 sm:flex-row sm:items-center">
        <span
          className={
            installed
              ? "grid size-10 shrink-0 place-items-center rounded-md bg-primary/10 text-primary"
              : "grid size-10 shrink-0 place-items-center rounded-md bg-warning/15 text-amber-600 dark:text-warning"
          }
        >
          <Database className="size-5" />
        </span>
        <div className="min-w-0 flex-1">
          {job ? (
            <>
              <p className="text-sm font-medium">A MariaDB job is running</p>
              <p className="text-[13px] text-muted-foreground">Follow the live progress on the MariaDB Server page.</p>
            </>
          ) : installed ? (
            <>
              <p className="flex flex-wrap items-center gap-2 text-sm font-medium">
                MariaDB {s?.version.split("-")[0] ?? status.version}
                <ServiceBadge state={status.service.active_state} />
              </p>
              <p className="text-[13px] text-muted-foreground">
                {s
                  ? `Up ${formatDuration(s.uptime)} · ${s.threads_connected} connections · ${s.databases} databases · ${formatBytes(s.data_size)} data · binlog ${s.log_bin ? "on" : "off"}`
                  : "Server details unavailable while the service is not running."}
              </p>
            </>
          ) : (
            <>
              <p className="text-sm font-medium">MariaDB is not installed</p>
              <p className="text-[13px] text-muted-foreground">
                Install a MariaDB version to unlock live query metrics, configuration, users and backups. The node is prepared as a
                Galera-ready primary.
              </p>
            </>
          )}
        </div>
        <Button variant="outline" nativeButton={false} render={<Link href="/mariadb" />} className="shrink-0">
          {job ? "View progress" : installed ? "Manage server" : "Choose version"} <ArrowRight />
        </Button>
      </div>
    </div>
  );
}

const QPS = [{ key: "qps", label: "Queries/s", get: (s: { db?: { qps: number } }) => s.db?.qps }];
const CONNS = [
  { key: "con", label: "Connected", get: (s: { db?: { threads_connected: number } }) => s.db?.threads_connected },
  { key: "run", label: "Running", get: (s: { db?: { threads_running: number } }) => s.db?.threads_running },
];

function DbActivity() {
  const { points } = useMetrics(900);
  return (
    <div className="mt-4 grid gap-4 lg:grid-cols-2">
      <TimeChart title="Queries per second" description="Last 15 minutes" data={points} series={QPS} format={formatNumber} height={150} />
      <TimeChart title="Connections" description="Last 15 minutes" data={points} series={CONNS} format={(n) => formatNumber(n, 0)} height={150} />
    </div>
  );
}

export default function DashboardPage() {
  const { data: sys } = useQuery({
    queryKey: ["system-info"],
    queryFn: () => api.get<SystemInfo>("/system/info"),
    refetchInterval: 5_000,
  });
  const { data: jobs } = useQuery({ queryKey: ["jobs", 6], queryFn: () => api.get<Job[]>("/jobs?limit=6") });
  const { data: mdb } = useMariaDbStatus();

  const memPct = sys ? (sys.mem_used / sys.mem_total) * 100 : 0;
  const diskPct = sys && sys.disk_total ? (sys.disk_used / sys.disk_total) * 100 : 0;

  return (
    <>
      <PageHeader
        title="Dashboard"
        description={sys ? `${sys.hostname} · ${sys.os.pretty_name} · ${sys.os.arch}` : "Loading server details…"}
        actions={
          mdb && !mdb.installed ? (
            <Button nativeButton={false} render={<Link href="/mariadb" />}>
              <Database /> Install MariaDB
            </Button>
          ) : undefined
        }
      />

      <MariaDbCallout status={mdb} />

      {/* Resource stats */}
      <div className="grid gap-4 sm:grid-cols-2 xl:grid-cols-4">
        {sys ? (
          <>
            <StatCard
              label="CPU usage"
              value={`${sys.cpu_usage.toFixed(1)}%`}
              hint={`${sys.cpu_count} cores · load ${sys.load_avg.map((l) => l.toFixed(2)).join("  ")}`}
              icon={Cpu}
              percent={sys.cpu_usage}
              showBadge={false}
            />
            <StatCard
              label="Memory"
              value={formatBytes(sys.mem_used)}
              hint={`of ${formatBytes(sys.mem_total)} · swap ${formatBytes(sys.swap_used)}`}
              icon={MemoryStick}
              percent={memPct}
            />
            <StatCard
              label="Disk ( / )"
              value={formatBytes(sys.disk_used)}
              hint={`of ${formatBytes(sys.disk_total)} · ${formatBytes(sys.disk_total - sys.disk_used)} free`}
              icon={HardDrive}
              percent={diskPct}
            />
            <StatCard label="Uptime" value={formatDuration(sys.uptime_secs)} hint={`Kernel ${sys.kernel}`} icon={Clock} />
          </>
        ) : (
          Array.from({ length: 4 }).map((_, i) => <Skeleton key={i} className="h-[118px] rounded-lg" />)
        )}
      </div>

      {mdb?.installed && <DbActivity />}

      <div className="mt-4 grid gap-4 xl:grid-cols-3">
        <PanelCard
          className="xl:col-span-2"
          title="Recent activity"
          description="Installs, backups and restores"
          bodyClassName="p-0"
          action={
            <Button variant="ghost" size="sm" nativeButton={false} render={<Link href="/jobs" />}>
              View all <ArrowUpRight />
            </Button>
          }
        >
          {jobs && jobs.length > 0 ? (
            <ul className="divide-y">
              {jobs.map((j) => (
                <li key={j.id}>
                  <Link href={`/jobs/view?id=${j.id}`} className="flex items-center gap-3 px-4 py-2.5 hover:bg-muted/50">
                    <div className="min-w-0 flex-1">
                      <p className="truncate text-[13px] font-medium">{j.title}</p>
                      <p className="text-xs text-muted-foreground">
                        {j.kind} · {timeAgo(j.created_at)}
                      </p>
                    </div>
                    <JobStatusBadge status={j.status} />
                  </Link>
                </li>
              ))}
            </ul>
          ) : (
            <div className="flex flex-col items-center justify-center gap-1 px-4 py-12 text-center">
              <p className="text-[13px] font-medium">No activity yet</p>
              <p className="text-xs text-muted-foreground">Jobs appear here with live logs as soon as you start one.</p>
            </div>
          )}
        </PanelCard>

        <PanelCard title="Getting started" description="Recommended setup for a new server" bodyClassName="p-2">
          <ol>
            {SETUP_STEPS.map((s, i) => {
              const done = i === 0 && !!mdb?.installed;
              return (
              <li key={s.label}>
                <Link href={s.href} className="group flex items-center gap-3 rounded-md px-2 py-2 hover:bg-muted/60">
                  {done ? (
                    <span className="grid size-6 shrink-0 place-items-center rounded-full bg-primary text-primary-foreground">
                      <Check className="size-3.5" />
                    </span>
                  ) : (
                    <span className="relative grid size-6 shrink-0 place-items-center">
                      <Circle className="size-6 text-border" strokeWidth={1.5} />
                      <span className="absolute text-[11px] font-medium text-muted-foreground">{i + 1}</span>
                    </span>
                  )}
                  <span className="min-w-0 flex-1">
                    <span className={done ? "block truncate text-[13px] font-medium text-muted-foreground line-through" : "block truncate text-[13px] font-medium"}>{s.label}</span>
                    <span className="block truncate text-xs text-muted-foreground">{s.desc}</span>
                  </span>
                  <ArrowRight className="size-3.5 text-muted-foreground opacity-0 transition-opacity group-hover:opacity-100" />
                </Link>
              </li>
              );
            })}
          </ol>
        </PanelCard>
      </div>
    </>
  );
}
