"use client";

import { Activity, Gauge, Timer, Users } from "lucide-react";
import type { MetricSample } from "@/lib/types";
import { formatBytesRate, formatNumber, formatPct, formatRate } from "@/lib/format";
import { useMetrics } from "@/hooks/use-metrics";
import { StatCard } from "@/components/panel/stat-card";
import { Skeleton } from "@/components/ui/skeleton";
import { TimeChart, type SeriesDef } from "./time-chart";

const d = (f: (db: NonNullable<MetricSample["db"]>) => number) => (s: MetricSample) => (s.db ? f(s.db) : undefined);

const S = {
  queries: [
    { key: "sel", label: "SELECT", get: d((x) => x.select_ps) },
    { key: "ins", label: "INSERT", get: d((x) => x.insert_ps) },
    { key: "upd", label: "UPDATE", get: d((x) => x.update_ps) },
    { key: "del", label: "DELETE", get: d((x) => x.delete_ps) },
  ],
  connections: [
    { key: "con", label: "Connected", get: d((x) => x.threads_connected) },
    { key: "run", label: "Running", get: d((x) => x.threads_running) },
  ],
  rows: [
    { key: "rr", label: "Read", get: d((x) => x.rows_read_ps) },
    { key: "ri", label: "Written", get: d((x) => x.rows_inserted_ps) },
    { key: "ru", label: "Updated", get: d((x) => x.rows_updated_ps) },
    { key: "rd", label: "Deleted", get: d((x) => x.rows_deleted_ps) },
  ],
  bufferPool: [
    { key: "hit", label: "Hit ratio", get: d((x) => x.bp_hit) },
    { key: "used", label: "Used", get: d((x) => x.bp_used_pct) },
    { key: "dirty", label: "Dirty", get: d((x) => x.bp_dirty_pct) },
  ],
  iops: [
    { key: "dr", label: "Disk reads", get: (s) => s.disk_r_iops },
    { key: "dw", label: "Disk writes", get: (s) => s.disk_w_iops },
    { key: "ir", label: "InnoDB reads", get: d((x) => x.innodb_reads_ps) },
    { key: "iw", label: "InnoDB writes (page + log)", get: d((x) => x.innodb_writes_ps) },
  ],
  traffic: [
    { key: "in", label: "Received", get: d((x) => x.bytes_in_ps) },
    { key: "out", label: "Sent", get: d((x) => x.bytes_out_ps) },
  ],
  system: [
    { key: "cpu", label: "CPU", get: (s) => s.cpu },
    { key: "mem", label: "Memory", get: (s) => (s.mem_total ? (100 * s.mem_used) / s.mem_total : undefined) },
  ],
  problems: [
    { key: "slow", label: "Slow queries", get: d((x) => x.slow_ps) },
    { key: "tmp", label: "Disk temp tables", get: d((x) => x.tmp_disk_ps) },
    { key: "lock", label: "Lock waits", get: d((x) => x.lock_waits_ps) },
    { key: "abort", label: "Aborted conns", get: d((x) => x.aborted_ps) },
  ],
} satisfies Record<string, SeriesDef[]>;

export function Performance({ range }: { range: number }) {
  const { points, loaded, latest } = useMetrics(range);
  const db = latest?.db;

  if (!loaded) {
    return (
      <div className="grid gap-4 lg:grid-cols-2">
        {Array.from({ length: 4 }).map((_, i) => (
          <Skeleton key={i} className="h-56 rounded-lg" />
        ))}
      </div>
    );
  }

  return (
    <div className="space-y-4">
      <div className="grid gap-4 sm:grid-cols-2 xl:grid-cols-4">
        <StatCard label="Queries / sec" value={db ? formatNumber(db.qps) : "—"} hint={db ? `${formatNumber(db.tps)} transactions/s` : "MariaDB offline"} icon={Activity} />
        <StatCard
          label="Connections"
          value={db ? formatNumber(db.threads_connected, 0) : "—"}
          hint={db ? `${formatNumber(db.threads_running, 0)} running · ${formatRate(db.conn_ps)} new` : undefined}
          icon={Users}
        />
        <StatCard
          label="Buffer pool hit"
          value={db ? formatPct(db.bp_hit, 2) : "—"}
          hint={db ? `${formatPct(db.bp_used_pct)} used · ${formatPct(db.bp_dirty_pct)} dirty` : undefined}
          icon={Gauge}
        />
        <StatCard
          label="Slow queries"
          value={db ? formatRate(db.slow_ps) : "—"}
          hint={db ? `${formatRate(db.tmp_disk_ps)} disk temp tables` : undefined}
          icon={Timer}
        />
      </div>

      <div className="grid gap-4 lg:grid-cols-2">
        <TimeChart title="Queries per second" description="By statement type" data={points} series={S.queries} format={formatNumber} />
        <TimeChart title="Connections" description="Client threads" data={points} series={S.connections} format={(n) => formatNumber(n, 0)} />
        <TimeChart title="InnoDB row operations" description="Rows per second" data={points} series={S.rows} format={formatNumber} />
        <TimeChart title="Buffer pool" description="Percent" data={points} series={S.bufferPool} format={(n) => formatPct(n)} yMax={100} />
        <TimeChart title="I/O operations" description="Operations per second" data={points} series={S.iops} format={formatNumber} />
        <TimeChart title="MariaDB network traffic" description="Client protocol bytes" data={points} series={S.traffic} format={formatBytesRate} />
        <TimeChart title="System load" description="Percent of host capacity" data={points} series={S.system} format={(n) => formatPct(n, 0)} yMax={100} />
        <TimeChart title="Warning signals" description="Events per second" data={points} series={S.problems} format={formatNumber} />
      </div>
    </div>
  );
}
