"use client";

import { useEffect, useRef, useState } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { wsUrl } from "@/lib/api";
import type { Job, JobEvent, JobStatus, LogLine } from "@/lib/types";
import { cn } from "@/lib/utils";
import { JobStatusBadge } from "./job-status";

/** Live view of a job: progress bar, current step and streaming terminal output.
 *  Render with `key={job.id}` so state resets when switching jobs. */
export function JobConsole({ job, className }: { job: Job; className?: string }) {
  const qc = useQueryClient();
  const [lines, setLines] = useState<LogLine[]>([]);
  const [progress, setProgress] = useState(job.progress);
  const [step, setStep] = useState<string | null>(job.step);
  const [status, setStatus] = useState<JobStatus>(job.status);
  const [error, setError] = useState<string | null>(job.error);
  const [follow, setFollow] = useState(true);
  const boxRef = useRef<HTMLDivElement>(null);

  useEffect(() => {
    const ws = new WebSocket(wsUrl(`/jobs/${job.id}/ws`));
    ws.onmessage = (msg) => {
      const ev = JSON.parse(msg.data) as JobEvent;
      if (ev.type === "log") {
        setLines((prev) => (prev.length && prev[prev.length - 1].seq >= ev.seq ? prev : [...prev, ev]));
      } else if (ev.type === "progress") {
        setProgress(ev.progress);
        if (ev.step) setStep(ev.step);
      } else if (ev.type === "status") {
        setStatus(ev.status);
        setError(ev.error);
        qc.invalidateQueries({ queryKey: ["jobs"] });
        qc.invalidateQueries({ queryKey: ["job", job.id] });
      }
    };
    return () => ws.close();
  }, [job.id, qc]);

  useEffect(() => {
    if (follow && boxRef.current) boxRef.current.scrollTop = boxRef.current.scrollHeight;
  }, [lines, follow]);

  return (
    <div className={cn("overflow-hidden rounded-lg border bg-card", className)}>
      <div className="space-y-3 border-b p-4">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <div className="min-w-0">
            <p className="truncate text-sm font-medium">{job.title}</p>
            <p className="truncate text-xs text-muted-foreground">{step ?? "Starting…"}</p>
          </div>
          <JobStatusBadge status={status} />
        </div>
        <div className="flex items-center gap-3">
          <div className="h-1.5 flex-1 overflow-hidden rounded-full bg-muted">
            <div
              className={cn(
                "h-full rounded-full transition-all duration-500",
                status === "failed" ? "bg-destructive" : status === "success" ? "bg-success" : "bg-brand",
              )}
              style={{ width: `${progress}%` }}
            />
          </div>
          <span className="w-10 text-right text-xs font-medium tabular-nums">{progress}%</span>
        </div>
        {error && <p className="rounded-lg bg-destructive/10 px-3 py-2 text-sm text-destructive">{error}</p>}
      </div>
      <div
        ref={boxRef}
        onScroll={(e) => {
          const el = e.currentTarget;
          setFollow(el.scrollHeight - el.scrollTop - el.clientHeight < 40);
        }}
        className="h-80 overflow-auto bg-[oklch(0.17_0.008_165)] p-4 font-mono text-xs leading-relaxed text-zinc-200 sm:h-96"
      >
        {lines.length === 0 && <p className="text-zinc-500">Waiting for output…</p>}
        {lines.map((l) => (
          <div
            key={l.seq}
            className={cn(
              "break-all whitespace-pre-wrap",
              l.stream === "err" && "text-rose-300",
              l.stream === "info" && l.line.startsWith("==>") && "font-semibold text-emerald-300",
              l.stream === "info" && l.line.startsWith("$") && "text-lime-200/80",
            )}
          >
            {l.line}
          </div>
        ))}
      </div>
    </div>
  );
}
