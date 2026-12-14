"use client";

import Link from "next/link";
import { useState } from "react";
import { Database } from "lucide-react";
import { cn } from "@/lib/utils";
import { useMariaDbStatus } from "@/hooks/use-mariadb";
import { PageHeader } from "@/components/panel/page-header";
import { Performance } from "@/components/monitoring/performance";
import { Processes } from "@/components/monitoring/processes";
import { SlowQueries } from "@/components/monitoring/slow-queries";
import { InnoDbStatus, StatusVariables } from "@/components/monitoring/status-vars";
import { Button } from "@/components/ui/button";
import { Skeleton } from "@/components/ui/skeleton";
import { Tabs, TabsContent, TabsList, TabsTrigger } from "@/components/ui/tabs";

const RANGES = [
  { label: "15m", secs: 900 },
  { label: "1h", secs: 3600 },
  { label: "6h", secs: 21600 },
  { label: "24h", secs: 86400 },
];

function RangePicker({ value, onChange }: { value: number; onChange: (v: number) => void }) {
  return (
    <div role="radiogroup" aria-label="Time range" className="inline-flex rounded-md border bg-card p-0.5">
      {RANGES.map((r) => (
        <button
          key={r.secs}
          type="button"
          role="radio"
          aria-checked={value === r.secs}
          onClick={() => onChange(r.secs)}
          className={cn(
            "rounded px-2.5 py-1 text-xs font-medium transition-colors",
            value === r.secs ? "bg-primary text-primary-foreground" : "text-muted-foreground hover:text-foreground",
          )}
        >
          {r.label}
        </button>
      ))}
    </div>
  );
}

export default function MonitoringPage() {
  const [range, setRange] = useState(3600);
  const [tab, setTab] = useState("performance");
  const { data: status } = useMariaDbStatus(10_000);
  const running = status?.service.active_state === "active";

  return (
    <>
      <PageHeader
        title="Monitoring"
        description={
          <span className="inline-flex items-center gap-2">
            <span className="relative flex size-2">
              <span className="absolute inline-flex size-full animate-ping rounded-full bg-success opacity-50" />
              <span className="relative inline-flex size-2 rounded-full bg-success" />
            </span>
            Live · sampled every 5 seconds · 24h history
          </span>
        }
        actions={tab === "performance" ? <RangePicker value={range} onChange={setRange} /> : undefined}
      />

      {!status ? (
        <Skeleton className="h-80 rounded-lg" />
      ) : !status.installed ? (
        <div className="flex flex-col items-center gap-3 rounded-lg border bg-card px-4 py-14 text-center">
          <span className="grid size-10 place-items-center rounded-md bg-warning/15 text-amber-600 dark:text-warning">
            <Database className="size-5" />
          </span>
          <p className="text-sm font-medium">MariaDB is not installed</p>
          <p className="text-[13px] text-muted-foreground">Install MariaDB to start collecting database metrics.</p>
          <Button nativeButton={false} render={<Link href="/mariadb" />}>
            Install MariaDB
          </Button>
        </div>
      ) : (
        <Tabs value={tab} onValueChange={(v) => setTab(String(v))}>
          <TabsList variant="line" className="mb-4 h-9 w-full justify-start overflow-x-auto rounded-none border-b p-0 [scrollbar-width:none] [&::-webkit-scrollbar]:hidden">
            <TabsTrigger value="performance" className="flex-none px-3">Performance</TabsTrigger>
            <TabsTrigger value="processes" className="flex-none px-3">Processes</TabsTrigger>
            <TabsTrigger value="slow" className="flex-none px-3">Slow queries</TabsTrigger>
            <TabsTrigger value="status" className="flex-none px-3">Status variables</TabsTrigger>
            <TabsTrigger value="innodb" className="flex-none px-3">InnoDB</TabsTrigger>
          </TabsList>

          {!running && tab !== "performance" && (
            <div className="mb-4 rounded-lg border border-warning/40 bg-warning/10 px-4 py-3 text-[13px]">
              MariaDB is not running — live views need the service to be started.
            </div>
          )}

          <TabsContent value="performance">
            <Performance key={range} range={range} />
          </TabsContent>
          <TabsContent value="processes">{running && <Processes />}</TabsContent>
          <TabsContent value="slow">{running && <SlowQueries />}</TabsContent>
          <TabsContent value="status">{running && <StatusVariables />}</TabsContent>
          <TabsContent value="innodb">{running && <InnoDbStatus />}</TabsContent>
        </Tabs>
      )}
    </>
  );
}
