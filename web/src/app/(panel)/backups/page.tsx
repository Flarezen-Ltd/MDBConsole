"use client";

import Link from "next/link";
import { useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { AlertTriangle, Clock, Database, HardDrive, Layers } from "lucide-react";
import { api } from "@/lib/api";
import type { BinlogSummary, KeyStatus } from "@/lib/types";
import { formatBytes, timeAgo } from "@/lib/format";
import { useMariaDbStatus } from "@/hooks/use-mariadb";
import { useNow } from "@/hooks/use-now";
import { PageHeader } from "@/components/panel/page-header";
import { StatCard } from "@/components/panel/stat-card";
import { KeySetup } from "@/components/backups/key-setup";
import { Destinations } from "@/components/backups/destinations";
import { Schedules } from "@/components/backups/schedules";
import { History, useHistory } from "@/components/backups/history";
import { Button } from "@/components/ui/button";
import { Skeleton } from "@/components/ui/skeleton";
import { Tabs, TabsContent, TabsList, TabsTrigger } from "@/components/ui/tabs";

function Overview() {
  const now = useNow();
  const { data: hist } = useHistory();
  const { data: bl } = useQuery({ queryKey: ["backup-binlogs"], queryFn: () => api.get<BinlogSummary[]>("/backups/binlogs"), refetchInterval: 30_000 });
  const ok = (hist ?? []).filter((b) => b.status === "success");
  const lastFull = ok.find((b) => b.kind === "physical" || b.kind === "logical");
  const lastPhysical = ok.find((b) => b.kind === "physical");
  const lastFailed = (hist ?? []).find((b) => b.status === "failed");
  const binlog = (bl ?? []).reduce<BinlogSummary | null>((a, b) => (!a || (b.last_ts ?? 0) > (a.last_ts ?? 0) ? b : a), null);
  const fullBytes = ok.reduce((s, b) => s + b.size_bytes, 0);
  const binBytes = (bl ?? []).reduce((s, b) => s + b.size_bytes, 0);
  const rpoMin = binlog?.last_ts ? Math.round((now - binlog.last_ts) / 60) : null;

  return (
    <div className="space-y-4">
      {lastFailed && (!lastFull || lastFailed.started_at > lastFull.started_at) && (
        <div className="flex gap-3 rounded-lg border border-destructive/30 bg-destructive/5 px-4 py-3 text-[13px]">
          <AlertTriangle className="mt-0.5 size-4 shrink-0 text-destructive" />
          <div className="min-w-0">
            <p className="font-medium text-destructive">The most recent backup failed ({timeAgo(lastFailed.started_at)})</p>
            <p className="truncate text-muted-foreground">{lastFailed.error}</p>
          </div>
        </div>
      )}
      <div className="grid gap-4 sm:grid-cols-2 xl:grid-cols-4">
        <StatCard
          label="Last full backup"
          value={lastFull ? timeAgo(lastFull.started_at) : "Never"}
          hint={lastFull ? `${lastFull.kind} · ${formatBytes(lastFull.size_bytes)}` : "Create a schedule or run one now"}
          icon={HardDrive}
        />
        <StatCard
          label="Point-in-time coverage"
          value={rpoMin == null ? "Off" : rpoMin < 60 ? `${rpoMin} min ago` : timeAgo(binlog!.last_ts)}
          hint={binlog ? `${binlog.files} binlog files · ${lastPhysical ? "restorable to any minute" : "needs a physical backup"}` : "Add a binlog schedule"}
          icon={Layers}
        />
        <StatCard label="Full backups stored" value={ok.length} hint={formatBytes(fullBytes)} icon={Database} />
        <StatCard label="Total storage" value={formatBytes(fullBytes + binBytes)} hint={`${formatBytes(binBytes)} in binary logs`} icon={Clock} />
      </div>
      <div>
        <h2 className="mb-2 text-sm font-medium">Recent backups</h2>
        <History compact />
      </div>
    </div>
  );
}

export default function BackupsPage() {
  const [tab, setTab] = useState("overview");
  const { data: mdb } = useMariaDbStatus(15_000);
  const { data: key, isLoading } = useQuery({ queryKey: ["backup-key"], queryFn: () => api.get<KeyStatus>("/backups/key") });
  const running = mdb?.service.active_state === "active";

  return (
    <>
      <PageHeader title="Backups" description="Encrypted, compressed backups to S3-compatible storage — full snapshots plus point-in-time binary logs." />
      {mdb && !mdb.installed ? (
        <div className="flex flex-col items-center gap-3 rounded-lg border bg-card px-4 py-14 text-center">
          <Database className="size-6 text-muted-foreground" />
          <p className="text-sm font-medium">MariaDB is not installed</p>
          <Button nativeButton={false} render={<Link href="/mariadb" />}>
            Install MariaDB
          </Button>
        </div>
      ) : isLoading || !key ? (
        <Skeleton className="h-40 rounded-lg" />
      ) : (
        <div className="space-y-4">
          <KeySetup status={key} />
          {key.configured && (
            <Tabs value={tab} onValueChange={(v) => setTab(String(v))}>
              <TabsList variant="line" className="mb-4 h-9 w-full justify-start overflow-x-auto rounded-none border-b p-0 [scrollbar-width:none] [&::-webkit-scrollbar]:hidden">
                <TabsTrigger value="overview" className="flex-none px-3">Overview</TabsTrigger>
                <TabsTrigger value="schedules" className="flex-none px-3">Schedules</TabsTrigger>
                <TabsTrigger value="destinations" className="flex-none px-3">Destinations</TabsTrigger>
                <TabsTrigger value="history" className="flex-none px-3">History</TabsTrigger>
              </TabsList>
              {!running && (
                <div className="mb-4 rounded-lg border border-warning/40 bg-warning/10 px-4 py-3 text-[13px]">MariaDB is not running — backups will fail until it is started.</div>
              )}
              <TabsContent value="overview">
                <Overview />
              </TabsContent>
              <TabsContent value="schedules">
                <Schedules disabled={!running} />
              </TabsContent>
              <TabsContent value="destinations">
                <Destinations />
              </TabsContent>
              <TabsContent value="history">
                <History />
              </TabsContent>
            </Tabs>
          )}
        </div>
      )}
    </>
  );
}
