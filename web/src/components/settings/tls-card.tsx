"use client";

import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { toast } from "sonner";
import { Loader2, Lock, ShieldAlert, ShieldCheck } from "lucide-react";
import { api, ApiError } from "@/lib/api";
import { formatTime } from "@/lib/format";
import { PanelCard } from "@/components/panel/panel-card";
import { JobDialog } from "@/components/panel/job-dialog";
import { Button } from "@/components/ui/button";
import { useConfirm } from "@/components/ui/confirm";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { Badge } from "@/components/ui/badge";
import { Switch } from "@/components/ui/switch";
import { useNow } from "@/hooks/use-now";

interface Tls {
  enabled: boolean;
  mode: "self-signed" | "letsencrypt" | "custom" | "none";
  cert: { subject: string; issuer: string; not_after: number; names: string[]; self_signed: boolean } | null;
  domain: string | null;
  email: string | null;
  staging: boolean | null;
  last_error: string | null;
  port: number;
  active_job: string | null;
}

const MODE_LABEL = { "self-signed": "Self-signed", letsencrypt: "Let's Encrypt", custom: "Custom certificate", none: "No certificate" } as const;

export function TlsCard() {
  const ask = useConfirm();
  const qc = useQueryClient();
  const now = useNow(60_000);
  const { data } = useQuery({
    queryKey: ["tls"],
    queryFn: () => api.get<Tls>("/tls"),
    refetchInterval: (q) => (q.state.data?.active_job ? 3000 : false),
  });
  const [domain, setDomain] = useState("");
  const [email, setEmail] = useState("");
  const [staging, setStaging] = useState(false);
  const [job, setJob] = useState<string | null>(null);

  const issue = useMutation({
    mutationFn: () => api.post<{ job_id: string }>("/tls/issue", { domain, email, staging }),
    onSuccess: (r) => setJob(r.job_id),
    onError: (e) => toast.error(e instanceof ApiError ? e.message : "Could not start"),
  });
  const revert = useMutation({
    mutationFn: () => api.post("/tls/revert"),
    onSuccess: () => {
      toast.success("Switched back to a self-signed certificate");
      qc.invalidateQueries({ queryKey: ["tls"] });
    },
    onError: (e) => toast.error(e instanceof ApiError ? e.message : "Failed"),
  });

  if (!data) return null;
  if (!data.enabled) {
    return (
      <PanelCard title="HTTPS certificate" description="TLS is disabled (development mode).">
        <p className="text-[13px] text-muted-foreground">Nothing to configure.</p>
      </PanelCard>
    );
  }
  const days = data.cert ? Math.floor((data.cert.not_after - now) / 86400) : null;
  const managed = data.mode === "letsencrypt";

  return (
    <PanelCard
      title="HTTPS certificate"
      description="Replace the self-signed certificate with a trusted one from Let's Encrypt."
      action={<Badge variant={managed ? "default" : "secondary"}>{MODE_LABEL[data.mode]}</Badge>}
    >
      <div className="space-y-4">
        {data.cert && (
          <dl className="grid gap-x-6 gap-y-1.5 text-[13px] sm:grid-cols-[auto_1fr]">
            <dt className="text-muted-foreground">Issued by</dt>
            <dd className="break-all">{data.cert.issuer}</dd>
            <dt className="text-muted-foreground">Names</dt>
            <dd className="break-all">{data.cert.names.join(", ") || data.cert.subject}</dd>
            <dt className="text-muted-foreground">Expires</dt>
            <dd>
              {formatTime(data.cert.not_after)}
              {days !== null && <span className={days < 14 ? "ml-2 text-destructive" : "ml-2 text-muted-foreground"}>({days} days)</span>}
            </dd>
          </dl>
        )}
        {managed && (
          <p className="flex items-start gap-2 rounded-md bg-primary/5 px-3 py-2 text-[13px]">
            <ShieldCheck className="mt-0.5 size-4 shrink-0 text-primary" />
            <span>
              Renews automatically 30 days before expiry. Open the panel at{" "}
              <a className="font-medium underline" href={`https://${data.domain}:${data.port}`}>
                https://{data.domain}:{data.port}
              </a>
              .{data.staging && " This is a Let's Encrypt staging certificate — browsers will not trust it."}
            </span>
          </p>
        )}
        {data.last_error && (
          <p className="flex items-start gap-2 rounded-md border border-destructive/25 bg-destructive/5 px-3 py-2 text-[13px] text-destructive">
            <ShieldAlert className="mt-0.5 size-4 shrink-0" />
            <span className="break-words">Last attempt failed: {data.last_error}</span>
          </p>
        )}

        <form
          className="space-y-3 border-t pt-4"
          onSubmit={(e) => {
            e.preventDefault();
            issue.mutate();
          }}
        >
          <div className="grid gap-3 sm:grid-cols-2">
            <div className="space-y-1.5">
              <Label htmlFor="tls-domain">Domain</Label>
              <Input id="tls-domain" placeholder="panel.example.com" value={domain} onChange={(e) => setDomain(e.target.value)} required />
            </div>
            <div className="space-y-1.5">
              <Label htmlFor="tls-email">Contact email</Label>
              <Input id="tls-email" type="email" placeholder="you@example.com" value={email} onChange={(e) => setEmail(e.target.value)} required />
            </div>
          </div>
          <p className="text-xs text-muted-foreground">
            The domain&apos;s DNS must point to this server, and port 80 must be reachable from the internet — the panel opens it for a few seconds during validation.
          </p>
          <div className="flex flex-wrap items-center justify-between gap-3">
            <label className="flex items-center gap-2 text-[13px]">
              <Switch checked={staging} onCheckedChange={setStaging} /> Use staging (testing only, untrusted)
            </label>
            <div className="flex gap-2">
              {data.mode !== "self-signed" && (
                <Button type="button" variant="outline" disabled={revert.isPending} onClick={() => ask({ title: "Switch back to a self-signed certificate?", confirmLabel: "Switch back" }).then((ok) => ok && revert.mutate())}>
                  Use self-signed
                </Button>
              )}
              <Button type="submit" disabled={issue.isPending || !!data.active_job}>
                {issue.isPending || data.active_job ? <Loader2 className="animate-spin" /> : <Lock />}
                {managed ? "Reissue" : "Get certificate"}
              </Button>
            </div>
          </div>
        </form>
      </div>
      <JobDialog
        jobId={job ?? null}
        onClose={() => {
          setJob(null);
          qc.invalidateQueries({ queryKey: ["tls"] });
        }}
      />
    </PanelCard>
  );
}
