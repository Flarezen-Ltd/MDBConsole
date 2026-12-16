"use client";

import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { toast } from "sonner";
import { ArrowUpCircle, CheckCircle2, Loader2, RefreshCw } from "lucide-react";
import { api, ApiError } from "@/lib/api";
import { PanelCard } from "@/components/panel/panel-card";
import { Markdown } from "@/components/panel/markdown";
import { formatTime } from "@/lib/format";
import { JobDialog } from "@/components/panel/job-dialog";
import { Button } from "@/components/ui/button";
import { useConfirm } from "@/components/ui/confirm";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { Badge } from "@/components/ui/badge";

export interface ReleaseNote {
  version: string;
  title: string | null;
  published_at: string | null;
  url: string | null;
  body: string;
}

export interface UpdateInfo {
  current: string;
  repo: string;
  has_token: boolean;
  latest: string | null;
  available: boolean;
  notes: string | null;
  published_at: string | null;
  releases: ReleaseNote[];
  checked_at: number;
  error: string | null;
  active_job: string | null;
  whats_new: { from: string; to: string; releases: ReleaseNote[] } | null;
}

/** Release notes, newest first. */
export function ReleaseList({ releases, empty }: { releases: ReleaseNote[]; empty?: string }) {
  if (releases.length === 0) return empty ? <p className="text-[13px] text-muted-foreground">{empty}</p> : null;
  return (
    <ol className="space-y-4">
      {releases.map((r) => (
        <li key={r.version} className="rounded-md border bg-muted/20 p-3">
          <div className="flex flex-wrap items-baseline gap-x-2">
            <h3 className="text-sm font-semibold">v{r.version}</h3>
            {r.published_at && <span className="text-xs text-muted-foreground">{formatTime(Math.floor(new Date(r.published_at).getTime() / 1000))}</span>}
            {r.url && (
              <a href={r.url} target="_blank" rel="noreferrer noopener" className="ml-auto text-xs text-primary underline underline-offset-2">
                on GitHub
              </a>
            )}
          </div>
          {r.title && <p className="text-[13px]">{r.title}</p>}
          <Markdown source={r.body || "No release notes."} />
        </li>
      ))}
    </ol>
  );
}

export function UpdateCard() {
  const ask = useConfirm();
  const qc = useQueryClient();
  const { data, isFetching } = useQuery({ queryKey: ["update"], queryFn: () => api.get<UpdateInfo>("/update"), staleTime: 5 * 60_000 });
  const [checking, setChecking] = useState(false);
  // "Check" bypasses the 15-minute server cache.
  async function recheck() {
    setChecking(true);
    try {
      qc.setQueryData(["update"], await api.get<UpdateInfo>("/update?refresh=true"));
    } catch (e) {
      toast.error(e instanceof ApiError ? e.message : "Could not check for updates");
    } finally {
      setChecking(false);
    }
  }
  const [job, setJob] = useState<string | null>(null);
  const [editing, setEditing] = useState(false);
  const [repo, setRepo] = useState("");
  const [token, setToken] = useState("");

  const apply = useMutation({
    mutationFn: () => api.post<{ job_id: string }>("/update/apply"),
    onSuccess: (r) => setJob(r.job_id),
    onError: (e) => toast.error(e instanceof ApiError ? e.message : "Update failed to start"),
  });
  const save = useMutation({
    mutationFn: (clearToken: boolean) => api.post("/update/config", { repo, token: clearToken ? "" : token || undefined }),
    onSuccess: () => {
      toast.success("Saved");
      setEditing(false);
      setToken("");
      qc.invalidateQueries({ queryKey: ["update"] });
    },
    onError: (e) => toast.error(e instanceof ApiError ? e.message : "Could not save"),
  });

  return (
    <PanelCard
      id="updates"
      title="Panel updates"
      description="Updates come from the public GitHub releases, are checksum-verified, and keep the previous binary for rollback."
      action={
        <Button variant="outline" size="sm" onClick={recheck} disabled={isFetching || checking}>
          <RefreshCw className={isFetching || checking ? "animate-spin" : ""} /> Check
        </Button>
      }
    >
      <div className="space-y-4">
        <div className="flex flex-wrap items-center gap-3 text-[13px]">
          <span>
            Installed <strong className="font-medium">v{data?.current ?? "…"}</strong>
          </span>
          {data?.available ? (
            <Badge>v{data.latest} available</Badge>
          ) : data?.latest ? (
            <span className="inline-flex items-center gap-1 text-emerald-700 dark:text-emerald-400">
              <CheckCircle2 className="size-4" /> Up to date
            </span>
          ) : null}
        </div>
        {data?.error && <p className="rounded-md border border-destructive/25 bg-destructive/5 px-3 py-2 text-[13px] break-words text-destructive">{data.error}</p>}
        {data?.available && data.releases.length > 0 && (
          <div>
            <h3 className="mb-2 text-[13px] font-medium">
              What you get ({data.releases.length} release{data.releases.length === 1 ? "" : "s"})
            </h3>
            <div className="max-h-96 overflow-y-auto pr-1">
              <ReleaseList releases={data.releases} />
            </div>
          </div>
        )}
        {data?.available && (
          <Button onClick={() => ask({ title: "Download and install the update?", description: "The panel restarts for a few seconds.", confirmLabel: "Download & install" }).then((ok) => ok && apply.mutate())} disabled={apply.isPending || !!data.active_job}>
            {apply.isPending ? <Loader2 className="animate-spin" /> : <ArrowUpCircle />} Update to v{data.latest}
          </Button>
        )}

        <div className="border-t pt-3">
          {editing ? (
            <form
              className="space-y-3"
              onSubmit={(e) => {
                e.preventDefault();
                save.mutate(false);
              }}
            >
              <div className="grid gap-3 sm:grid-cols-2">
                <div className="space-y-1.5">
                  <Label htmlFor="up-repo">GitHub repository</Label>
                  <Input id="up-repo" value={repo} onChange={(e) => setRepo(e.target.value)} placeholder="owner/name" required />
                </div>
                <div className="space-y-1.5">
                  <Label htmlFor="up-token">Access token {data?.has_token && "(saved — leave empty to keep)"}</Label>
                  <Input id="up-token" type="password" autoComplete="off" value={token} onChange={(e) => setToken(e.target.value)} placeholder="only for a private mirror" />
                </div>
              </div>
              <div className="flex flex-wrap gap-2">
                <Button type="submit" size="sm" disabled={save.isPending}>
                  Save
                </Button>
                {data?.has_token && (
                  <Button type="button" size="sm" variant="outline" onClick={() => save.mutate(true)}>
                    Remove token
                  </Button>
                )}
                <Button type="button" size="sm" variant="ghost" onClick={() => setEditing(false)}>
                  Cancel
                </Button>
              </div>
            </form>
          ) : (
            <p className="text-xs text-muted-foreground">
              Source: <code className="font-mono">{data?.repo}</code>{" "}
              <button
                className="underline hover:text-foreground"
                onClick={() => {
                  setRepo(data?.repo ?? "");
                  setEditing(true);
                }}
              >
                change
              </button>
            </p>
          )}
        </div>
      </div>
      <JobDialog
        jobId={job}
        onClose={() => {
          setJob(null);
          qc.invalidateQueries({ queryKey: ["update"] });
        }}
      />
    </PanelCard>
  );
}
