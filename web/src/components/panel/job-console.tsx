"use client";

import { useEffect, useRef, useState } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { api, wsUrl } from "@/lib/api";
import type { Job, JobEvent, JobStatus, LogLine } from "@/lib/types";
import { cn } from "@/lib/utils";
import { JobStatusBadge } from "./job-status";

const isFinal = (s: JobStatus) => s !== "running" && s !== "queued";
// stderr is often informational (apt, systemctl); only colour real errors red.
const ERROR_RE = /(^E:|^ERROR|\berror\b|\bfailed\b|\bfatal\b)/i;

/** Live view of a job: progress bar, current step and streaming terminal output.
 *  Streams over WebSocket and falls back to REST polling if the socket fails.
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
    let lastSeq = 0;
    let done = false;
    let pollTimer: ReturnType<typeof setTimeout> | undefined;

    const append = (incoming: LogLine[]) => {
      const fresh = incoming.filter((l) => l.seq > lastSeq);
      if (!fresh.length) return;
      lastSeq = fresh[fresh.length - 1].seq;
      setLines((prev) => [...prev, ...fresh]);
    };
    const finish = (s: JobStatus, err: string | null) => {
      done = true;
      setStatus(s);
      setError(err);
      qc.invalidateQueries({ queryKey: ["jobs"] });
      qc.invalidateQueries({ queryKey: ["job", job.id] });
      qc.invalidateQueries({ queryKey: ["mariadb-status"] });
    };

    const poll = async () => {
      try {
        const [logs, j] = await Promise.all([
          api.get<LogLine[]>(`/jobs/${job.id}/logs?after=${lastSeq}`),
          api.get<Job>(`/jobs/${job.id}`),
        ]);
        append(logs);
        setProgress(j.progress);
        if (j.step) setStep(j.step);
        if (isFinal(j.status)) return finish(j.status, j.error);
      } catch {
        /* retry */
      }
      if (!done) pollTimer = setTimeout(poll, 2000);
    };

    const ws = new WebSocket(wsUrl(`/jobs/${job.id}/ws`));
    ws.onmessage = (msg) => {
      const ev = JSON.parse(msg.data) as JobEvent;
      if (ev.type === "log") append([ev]);
      else if (ev.type === "progress") {
        setProgress(ev.progress);
        if (ev.step) setStep(ev.step);
      } else if (ev.type === "status") finish(ev.status, ev.error);
    };
    ws.onclose = () => {
      if (!done && pollTimer === undefined) poll();
    };
    return () => {
      done = true;
      clearTimeout(pollTimer);
      ws.onclose = null;
      ws.close();
    };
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
        {error && <p className="rounded-md bg-destructive/10 px-3 py-2 text-[13px] text-destructive">{error}</p>}
      </div>
      <div
        ref={boxRef}
        onScroll={(e) => {
          const el = e.currentTarget;
          setFollow(el.scrollHeight - el.scrollTop - el.clientHeight < 40);
        }}
        className="h-80 overflow-auto bg-[oklch(0.17_0.008_165)] p-4 font-mono text-xs leading-relaxed text-zinc-200 sm:h-[26rem]"
      >
        {lines.length === 0 && <p className="text-zinc-500">Waiting for output…</p>}
        {lines.map((l) => (
          <div
            key={l.seq}
            className={cn(
              "break-all whitespace-pre-wrap",
              l.stream === "err" && (ERROR_RE.test(l.line) ? "text-rose-300" : "text-zinc-400"),
              l.stream === "info" && l.line.startsWith("==>") && "mt-1 font-semibold text-emerald-300",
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
