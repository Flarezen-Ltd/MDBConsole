"use client";

import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { toast } from "sonner";
import { AlertTriangle, CheckCircle2, Info, Loader2, XCircle } from "lucide-react";
import { api, ApiError } from "@/lib/api";
import type { Job } from "@/lib/types";
import { formatBytes } from "@/lib/format";
import { JobConsole } from "@/components/panel/job-console";
import { Button } from "@/components/ui/button";
import { Skeleton } from "@/components/ui/skeleton";
import type { ImportDetail, ImportResult } from "./types";

export const errMsg = (e: unknown, fallback = "Something went wrong") => (e instanceof ApiError ? e.message : fallback);

export function Note({ level = "info", children }: { level?: "info" | "warn" | "error"; children: React.ReactNode }) {
  const Icon = level === "error" ? XCircle : level === "warn" ? AlertTriangle : Info;
  const tone = level === "error" ? "text-destructive bg-destructive/10" : level === "warn" ? "text-amber-700 dark:text-amber-400 bg-amber-500/10" : "text-muted-foreground bg-muted/50";
  return (
    <p className={`flex gap-2 rounded-md p-2.5 text-xs ${tone}`}>
      <Icon className="mt-px size-4 shrink-0" />
      <span className="min-w-0">{children}</span>
    </p>
  );
}

export function Field({ label, hint, children }: { label: string; hint?: string; children: React.ReactNode }) {
  return (
    <div className="space-y-1.5">
      <span className="text-[13px] font-medium">{label}</span>
      {children}
      {hint && <p className="text-xs text-muted-foreground">{hint}</p>}
    </div>
  );
}

/** Live console for a running import + cancel + the final report. */
export function RunningImport({ importId, jobId, onDone }: { importId: string; jobId: string; onDone: () => void }) {
  const qc = useQueryClient();
  const { data: job } = useQuery({
    queryKey: ["job", jobId],
    queryFn: () => api.get<Job>(`/jobs/${jobId}`),
    refetchInterval: (q) => (q.state.data?.status === "running" ? 3_000 : false),
  });
  const { data: detail } = useQuery({
    queryKey: ["import", importId, job?.status],
    queryFn: () => api.get<ImportDetail>(`/imports/${importId}`),
    enabled: !!job && job.status !== "running",
  });
  const cancel = useMutation({
    mutationFn: () => api.post(`/imports/${importId}/cancel`),
    onSuccess: () => toast.success("Cancelling…"),
    onError: (e) => toast.error(errMsg(e)),
  });
  if (!job) return <Skeleton className="h-96 rounded-lg" />;
  const running = job.status === "running";
  return (
    <div className="space-y-3">
      <JobConsole key={job.id} job={job} />
      {running && (
        <div className="flex justify-end">
          <Button variant="outline" onClick={() => cancel.mutate()} disabled={cancel.isPending}>
            {cancel.isPending && <Loader2 className="size-4 animate-spin" />} Cancel import
          </Button>
        </div>
      )}
      {!running && detail?.result && <ResultView r={detail.result} />}
      {!running && (
        <div className="flex justify-end">
          <Button
            onClick={() => {
              qc.invalidateQueries({ queryKey: ["imports"] });
              qc.invalidateQueries({ queryKey: ["databases"] });
              onDone();
            }}
          >
            Done
          </Button>
        </div>
      )}
    </div>
  );
}

const sum = (o: Record<string, number> | undefined) => Object.values(o ?? {}).reduce((a, b) => a + b, 0);

export function ResultView({ r }: { r: ImportResult }) {
  const v = r.verification;
  const vrows = Array.isArray(v) ? v : (v?.rows ?? []);
  const vsum = !Array.isArray(v) && v ? v : null;
  const fixes: string[] = [];
  if (sum(r.fixes.collations)) fixes.push(`${sum(r.fixes.collations)} MySQL 8 collation(s) mapped to MariaDB ones`);
  if (r.fixes.version_comments_removed) fixes.push(`${r.fixes.version_comments_removed} MySQL-8-only version comment(s) removed`);
  if (r.fixes.definers_rewritten) fixes.push(`${r.fixes.definers_rewritten} view/routine owner(s) rewritten`);
  const dropped = Object.entries(r.fixes.dropped ?? {}).map(([k, n]) => `${n} ${k}`);
  return (
    <div className="space-y-3 rounded-lg border p-4 text-[13px]">
      <div className="flex items-center gap-2 font-medium">
        <CheckCircle2 className="size-4 text-emerald-600" /> Report <span className="font-normal text-muted-foreground">· took {r.elapsed_secs}s</span>
      </div>
      <div className="overflow-x-auto">
        <table className="w-full text-left text-xs">
          <thead className="text-muted-foreground">
            <tr>
              <th className="py-1 pr-3 font-medium">Database</th>
              <th className="pr-3 font-medium">Tables</th>
              <th className="pr-3 font-medium">Rows (est.)</th>
              <th className="pr-3 font-medium">Size</th>
              <th className="pr-3 font-medium">Views</th>
              <th className="pr-3 font-medium">Routines</th>
              <th className="font-medium">Triggers</th>
            </tr>
          </thead>
          <tbody>
            {r.databases.map((d) => (
              <tr key={d.database} className="border-t">
                <td className="py-1 pr-3 font-mono">{d.database}</td>
                {d.error ? (
                  <td colSpan={6} className="text-destructive">{d.error}</td>
                ) : (
                  <>
                    <td className="pr-3">{d.tables}</td>
                    <td className="pr-3">{d.rows?.toLocaleString()}</td>
                    <td className="pr-3">{formatBytes(d.bytes ?? 0)}</td>
                    <td className="pr-3">{d.views}</td>
                    <td className="pr-3">{d.routines}</td>
                    <td>{d.triggers}</td>
                  </>
                )}
              </tr>
            ))}
          </tbody>
        </table>
      </div>
      {vsum && (
        <Note level={vsum.differing ? "warn" : "info"}>
          Row counts: {vsum.matching} of {vsum.checked} table(s) match the source{vsum.differing ? `, ${vsum.differing} differ` : ""}
          {vsum.skipped ? `, ${vsum.skipped} skipped` : ""}.
          {vrows.filter((x) => x.status !== "match").map((x) => (
            <span key={`${x.database}.${x.table}`} className="block font-mono">
              {x.database}.{x.table}: source {x.source_rows} / here {x.local_rows} ({x.status})
            </span>
          ))}
        </Note>
      )}
      {r.users && r.users.length > 0 && (
        <div>
          <div className="mb-1 font-medium">Accounts</div>
          <ul className="space-y-0.5 text-xs">
            {r.users.map((u) => (
              <li key={`${u.user}@${u.host}`}>
                <span className="font-mono">{u.user}@{u.host}</span> — {u.status}
                {u.note && <span className="text-muted-foreground"> ({u.note})</span>}
              </li>
            ))}
          </ul>
        </div>
      )}
      {fixes.length > 0 && <Note>Adjusted for MariaDB: {fixes.join("; ")}.</Note>}
      {dropped.length > 0 && <Note>Left out on purpose (not allowed or not portable): {dropped.join(", ")}.</Note>}
      {r.definer_fallback && <Note level="warn">{r.definer_fallback.message}</Note>}
      {Object.keys(r.warnings ?? {}).length > 0 && <Note level="warn">{Object.entries(r.warnings).map(([k, n]) => `${n} × ${k}`).join(", ")}</Note>}
      {r.error_count > 0 && (
        <Note level="error">
          {r.error_count} statement(s) failed and were skipped.
          {r.errors?.slice(0, 5).map((e, i) => (
            <span key={i} className="block font-mono">{e}</span>
          ))}
        </Note>
      )}
    </div>
  );
}
