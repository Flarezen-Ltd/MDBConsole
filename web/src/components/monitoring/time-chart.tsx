"use client";

import { useMemo } from "react";
import { CartesianGrid, Line, LineChart, ResponsiveContainer, Tooltip, XAxis, YAxis } from "recharts";
import type { MetricSample } from "@/lib/types";
import { formatClock, trimZeros } from "@/lib/format";
import { cn } from "@/lib/utils";

export interface SeriesDef {
  key: string;
  label: string;
  get: (s: MetricSample) => number | undefined;
}

/** Categorical slots in fixed order (validated palette in globals.css). */
const SLOT = ["var(--series-1)", "var(--series-2)", "var(--series-3)", "var(--series-4)"];

type Row = { ts: number } & Record<string, number | null>;

function TooltipBody({
  active,
  payload,
  label,
  series,
  format,
}: {
  active?: boolean;
  payload?: { dataKey: string; value: number | null }[];
  label?: number;
  series: SeriesDef[];
  format: (n: number) => string;
}) {
  if (!active || !payload?.length || label === undefined) return null;
  return (
    <div className="min-w-40 rounded-md border bg-popover px-3 py-2 text-xs shadow-md">
      <p className="mb-1.5 font-medium text-muted-foreground">{formatClock(label, true)}</p>
      <ul className="space-y-1">
        {series.map((s, i) => {
          const v = payload.find((p) => p.dataKey === s.key)?.value;
          return (
            <li key={s.key} className="flex items-center gap-2">
              <span className="h-0.5 w-3 rounded-full" style={{ background: SLOT[i] }} />
              <span className="text-muted-foreground">{s.label}</span>
              <span className="ml-auto pl-3 font-medium tabular-nums text-foreground">{v == null ? "—" : format(v)}</span>
            </li>
          );
        })}
      </ul>
    </div>
  );
}

export function TimeChart({
  title,
  description,
  data,
  series,
  format,
  height = 180,
  yMax,
  className,
}: {
  title: string;
  description?: string;
  data: MetricSample[];
  series: SeriesDef[];
  format: (n: number) => string;
  height?: number;
  /** fixed upper bound (e.g. 100 for percentages) */
  yMax?: number;
  className?: string;
}) {
  const rows = useMemo<Row[]>(
    () =>
      data.map((s) => {
        const r: Row = { ts: s.ts };
        for (const def of series) {
          const v = def.get(s);
          r[def.key] = v === undefined || !Number.isFinite(v) ? null : v;
        }
        return r;
      }),
    [data, series],
  );
  const latest = rows.length ? rows[rows.length - 1] : undefined;
  const single = series.length === 1;

  return (
    <section className={cn("rounded-lg border bg-card", className)}>
      <header className="flex flex-wrap items-start justify-between gap-x-4 gap-y-2 px-4 pt-3.5">
        <div className="min-w-0">
          <h3 className="text-[13px] font-medium">{title}</h3>
          {description && <p className="text-xs text-muted-foreground">{description}</p>}
        </div>
        {single && latest && (
          <span className="text-sm font-semibold tabular-nums">{latest[series[0].key] == null ? "—" : format(latest[series[0].key] as number)}</span>
        )}
      </header>
      {!single && (
        <ul className="flex flex-wrap gap-x-4 gap-y-1 px-4 pt-2 text-xs">
          {series.map((s, i) => (
            <li key={s.key} className="flex items-center gap-1.5">
              <span className="h-0.5 w-3 rounded-full" style={{ background: SLOT[i] }} />
              <span className="text-muted-foreground">{s.label}</span>
              <span className="font-medium tabular-nums">{latest?.[s.key] == null ? "—" : format(latest[s.key] as number)}</span>
            </li>
          ))}
        </ul>
      )}
      <div className="px-1 pt-2 pb-1" style={{ height }}>
        {rows.length < 2 ? (
          <div className="grid h-full place-items-center text-xs text-muted-foreground">Collecting data…</div>
        ) : (
          <ResponsiveContainer width="100%" height="100%">
            <LineChart data={rows} margin={{ top: 6, right: 12, bottom: 0, left: 0 }}>
              <CartesianGrid vertical={false} stroke="var(--border)" strokeDasharray="3 3" />
              <XAxis
                dataKey="ts"
                type="number"
                scale="time"
                domain={["dataMin", "dataMax"]}
                tickFormatter={(v: number) => formatClock(v)}
                tick={{ fontSize: 11, fill: "var(--muted-foreground)" }}
                axisLine={false}
                tickLine={false}
                minTickGap={48}
              />
              <YAxis
                width={52}
                domain={[0, yMax ?? "auto"]}
                tickFormatter={(v: number) => trimZeros(format(v))}
                tick={{ fontSize: 11, fill: "var(--muted-foreground)" }}
                axisLine={false}
                tickLine={false}
                tickCount={4}
                allowDecimals
              />
              <Tooltip
                cursor={{ stroke: "var(--muted-foreground)", strokeOpacity: 0.4, strokeWidth: 1 }}
                content={(p) => (
                  <TooltipBody
                    active={p.active}
                    payload={p.payload as unknown as { dataKey: string; value: number | null }[]}
                    label={p.label as number | undefined}
                    series={series}
                    format={format}
                  />
                )}
                isAnimationActive={false}
              />
              {series.map((s, i) => (
                <Line
                  key={s.key}
                  dataKey={s.key}
                  type="monotone"
                  stroke={SLOT[i]}
                  strokeWidth={2}
                  dot={false}
                  activeDot={{ r: 4, stroke: "var(--card)", strokeWidth: 2 }}
                  isAnimationActive={false}
                  connectNulls={false}
                />
              ))}
            </LineChart>
          </ResponsiveContainer>
        )}
      </div>
    </section>
  );
}
