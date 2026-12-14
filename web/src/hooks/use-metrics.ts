"use client";

import { useEffect, useState } from "react";
import { api } from "@/lib/api";
import type { MetricSample, MetricSeries } from "@/lib/types";

/** Live metrics window. Short ranges append new samples every 5s; long ranges
 *  (already downsampled server-side) refresh every minute.
 *  Remount (e.g. `key={range}`) to switch ranges with a clean state. */
export function useMetrics(range: number) {
  const [points, setPoints] = useState<MetricSample[]>([]);
  const [loaded, setLoaded] = useState(false);

  useEffect(() => {
    let cancelled = false;
    let timer: ReturnType<typeof setTimeout>;
    let last = 0;
    const incremental = range <= 3600;

    const tick = async (initial: boolean) => {
      try {
        if (initial || !incremental) {
          const r = await api.get<MetricSeries>(`/metrics?range=${range}`);
          if (cancelled) return;
          setPoints(r.points);
          last = r.points.at(-1)?.ts ?? 0;
        } else {
          const r = await api.get<MetricSeries>(`/metrics?range=${range}&since=${last}`);
          if (cancelled) return;
          if (r.points.length) {
            last = r.points.at(-1)!.ts;
            const cutoff = Date.now() / 1000 - range;
            setPoints((prev) => [...prev, ...r.points].filter((p) => p.ts >= cutoff));
          }
        }
        setLoaded(true);
      } catch {
        /* keep last data; retry next tick */
      }
      if (!cancelled) timer = setTimeout(() => tick(false), incremental ? 5_000 : 60_000);
    };
    tick(true);
    return () => {
      cancelled = true;
      clearTimeout(timer);
    };
  }, [range]);

  return { points, loaded, latest: points.at(-1) };
}
