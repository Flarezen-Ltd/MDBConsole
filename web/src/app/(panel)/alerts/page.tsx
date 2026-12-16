"use client";

import { useState } from "react";
import { keepPreviousData, useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { toast } from "sonner";
import { BellOff, BellRing, CheckCircle2, ChevronLeft, ChevronRight, Globe, Loader2, Mail, Pencil, Plus, Send, Trash2 } from "lucide-react";
import { api, ApiError } from "@/lib/api";
import { formatTime } from "@/lib/format";
import { cn } from "@/lib/utils";
import { useNow } from "@/hooks/use-now";
import { PageHeader } from "@/components/panel/page-header";
import { PanelCard } from "@/components/panel/panel-card";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { useConfirm } from "@/components/ui/confirm";
import { Input } from "@/components/ui/input";
import { Skeleton } from "@/components/ui/skeleton";
import { Switch } from "@/components/ui/switch";
import { NativeSelect } from "@/components/ui/native-select";
import { ChannelDialog, type Channel } from "@/components/alerts/channel-dialog";

interface Rule {
  id: string;
  title: string;
  description: string;
  severity: "info" | "warning" | "critical";
  enabled: boolean;
  threshold: number | null;
  threshold_label: string | null;
  threshold_min: number | null;
  threshold_max: number | null;
}
interface Overview {
  rules: Rule[];
  channels: Channel[];
  active: { key: string; rule: string; severity: string; message: string; since: number }[];
  mute_until: number;
  repeat_hours: number;
}
interface HistoryItem {
  id: number;
  ts: number;
  rule: string;
  severity: string;
  status: string;
  message: string;
  delivered: { channel: string; ok: boolean; error: string | null }[];
}

const err = (e: unknown, f: string) => (e instanceof ApiError ? e.message : f);
const sevVariant = (s: string) => (s === "critical" ? "destructive" : s === "warning" ? "default" : "secondary");
const KIND_ICON = { email: Mail, webhook: Globe, telegram: Send } as const;

function Channels({ data, refresh }: { data: Overview; refresh: () => void }) {
  const ask = useConfirm();
  const [editing, setEditing] = useState<Channel | null>(null);
  const [adding, setAdding] = useState(false);
  const test = useMutation({
    mutationFn: (id: number) => api.post(`/alerts/channels/${id}/test`),
    onSuccess: () => toast.success("Test message sent"),
    onError: (e) => toast.error(err(e, "Test failed")),
  });
  const del = useMutation({
    mutationFn: (id: number) => api.del(`/alerts/channels/${id}`),
    onSuccess: refresh,
    onError: (e) => toast.error(err(e, "Failed")),
  });
  const toggle = useMutation({
    mutationFn: (c: Channel) => api.post(`/alerts/channels/${c.id}`, { name: c.name, min_severity: c.min_severity, enabled: !c.enabled, config: { kind: c.kind, ...c.config, password: "", url: "", bot_token: "" } }),
    onSuccess: refresh,
    onError: (e) => toast.error(err(e, "Failed")),
  });
  return (
    <PanelCard
      title="Where alerts go"
      description="Email, a webhook (Slack, Discord, anything that accepts JSON) or Telegram."
      action={
        <Button size="sm" onClick={() => setAdding(true)}>
          <Plus /> Add channel
        </Button>
      }
    >
      {data.channels.length === 0 ? (
        <p className="flex items-start gap-2 rounded-md border border-amber-500/30 bg-amber-500/5 px-3 py-2 text-[13px]">
          <BellOff className="mt-0.5 size-4 shrink-0 text-amber-600" /> No channel yet — alerts are detected and recorded below, but nobody is told. Add one to get notified.
        </p>
      ) : (
        <ul className="divide-y rounded-md border text-[13px]">
          {data.channels.map((c) => {
            const Icon = KIND_ICON[c.kind];
            const where = c.kind === "email" ? (c.config.to as string[] | undefined)?.join(", ") : c.kind === "webhook" ? (c.config.url_host as string) : `chat ${c.config.chat_id}`;
            return (
              <li key={c.id} className="flex flex-wrap items-center gap-3 px-3 py-2.5">
                <Icon className="size-4 shrink-0 text-muted-foreground" />
                <span className="min-w-0 flex-1">
                  <span className="font-medium">{c.name}</span>
                  <span className="ml-2 text-xs text-muted-foreground">{where}</span>
                </span>
                <Badge variant="secondary" className="capitalize">
                  {c.min_severity}+
                </Badge>
                <Switch checked={c.enabled} onCheckedChange={() => toggle.mutate(c)} aria-label={`Enable ${c.name}`} />
                <span className="flex gap-1">
                  <Button size="icon-sm" variant="ghost" aria-label="Send test" onClick={() => test.mutate(c.id)} disabled={test.isPending}>
                    <Send />
                  </Button>
                  <Button size="icon-sm" variant="ghost" aria-label="Edit" onClick={() => setEditing(c)}>
                    <Pencil />
                  </Button>
                  <Button size="icon-sm" variant="ghost" aria-label="Delete" onClick={() => ask({ title: `Delete channel "${c.name}"?`, confirmLabel: "Delete", destructive: true }).then((ok) => ok && del.mutate(c.id))}>
                    <Trash2 />
                  </Button>
                </span>
              </li>
            );
          })}
        </ul>
      )}
      {(adding || editing) && (
        <ChannelDialog
          key={editing?.id ?? "new"}
          open
          channel={editing}
          onClose={() => {
            setAdding(false);
            setEditing(null);
          }}
          onSaved={() => {
            setAdding(false);
            setEditing(null);
            refresh();
          }}
        />
      )}
    </PanelCard>
  );
}

function Rules({ data, refresh }: { data: Overview; refresh: () => void }) {
  const [draft, setDraft] = useState<Record<string, { enabled: boolean; threshold: number | null }>>({});
  const [repeat, setRepeat] = useState<number | null>(null);
  const cur = (r: Rule) => draft[r.id] ?? { enabled: r.enabled, threshold: r.threshold };
  const dirty = Object.keys(draft).length > 0 || repeat !== null;
  const save = useMutation({
    mutationFn: () => {
      const rules: Record<string, { enabled: boolean; threshold: number | null }> = {};
      for (const r of data.rules) rules[r.id] = cur(r);
      return api.post("/alerts/settings", { rules, repeat_hours: repeat ?? data.repeat_hours });
    },
    onSuccess: () => {
      toast.success("Saved");
      setDraft({});
      setRepeat(null);
      refresh();
    },
    onError: (e) => toast.error(err(e, "Could not save")),
  });
  return (
    <PanelCard
      title="What to watch"
      description="A condition must hold for about a minute before it is reported, so short blips stay quiet."
      action={
        <Button size="sm" disabled={!dirty || save.isPending} onClick={() => save.mutate()}>
          {save.isPending && <Loader2 className="animate-spin" />} Save changes
        </Button>
      }
    >
      <ul className="divide-y rounded-md border">
        {data.rules.map((r) => {
          const c = cur(r);
          return (
            <li key={r.id} className="flex flex-wrap items-center gap-3 px-3 py-2.5">
              <Switch checked={c.enabled} onCheckedChange={(v) => setDraft({ ...draft, [r.id]: { ...c, enabled: v } })} aria-label={r.title} />
              <span className="min-w-0 flex-1">
                <span className="flex items-center gap-2 text-[13px] font-medium">
                  {r.title}
                  <Badge variant={sevVariant(r.severity)} className="capitalize">
                    {r.severity}
                  </Badge>
                </span>
                <span className="block text-xs text-muted-foreground">{r.description}</span>
              </span>
              {r.threshold_label && c.threshold !== null && (
                <label className="flex items-center gap-2 text-xs text-muted-foreground">
                  {r.threshold_label}
                  <Input
                    type="number"
                    className="h-8 w-24"
                    min={r.threshold_min ?? undefined}
                    max={r.threshold_max ?? undefined}
                    value={c.threshold}
                    disabled={!c.enabled}
                    onChange={(e) => setDraft({ ...draft, [r.id]: { ...c, threshold: Number(e.target.value) } })}
                  />
                </label>
              )}
            </li>
          );
        })}
      </ul>
      <label className="mt-3 flex items-center gap-2 text-[13px] text-muted-foreground">
        Remind me again every
        <Input type="number" min={1} max={168} className="h-8 w-20" value={repeat ?? data.repeat_hours} onChange={(e) => setRepeat(Number(e.target.value))} /> hours while a problem continues
      </label>
    </PanelCard>
  );
}

function History() {
  const [page, setPage] = useState(0);
  const PAGE = 15;
  const { data } = useQuery({ queryKey: ["alert-history", page], queryFn: () => api.get<{ total: number; items: HistoryItem[] }>(`/alerts/history?limit=${PAGE}&offset=${page * PAGE}`), placeholderData: keepPreviousData, refetchInterval: 15000 });
  const pages = Math.max(1, Math.ceil((data?.total ?? 0) / PAGE));
  return (
    <PanelCard title="History" bodyClassName="p-0">
      {data && data.items.length === 0 ? (
        <p className="px-4 py-8 text-center text-[13px] text-muted-foreground">Nothing has fired yet.</p>
      ) : (
        <ul className="divide-y text-[13px]">
          {data?.items.map((i) => (
            <li key={i.id} className="flex flex-wrap items-start gap-x-3 gap-y-1 px-4 py-2.5">
              <span className="w-36 shrink-0 text-xs text-muted-foreground">{formatTime(i.ts)}</span>
              <Badge variant={i.status === "resolved" ? "secondary" : sevVariant(i.severity)} className="capitalize">
                {i.status}
              </Badge>
              <span className="min-w-0 flex-1 break-words">{i.message.split("\n")[0]}</span>
              <span className="flex flex-wrap gap-1">
                {i.delivered.length === 0 && <span className="text-xs text-muted-foreground">not sent</span>}
                {i.delivered.map((d, k) => (
                  <span key={k} title={d.error ?? "delivered"} className={cn("rounded px-1.5 py-0.5 text-[11px]", d.ok ? "bg-emerald-500/10 text-emerald-700 dark:text-emerald-400" : "bg-destructive/10 text-destructive")}>
                    {d.channel}
                  </span>
                ))}
              </span>
            </li>
          ))}
        </ul>
      )}
      <div className="flex items-center justify-between border-t px-4 py-2.5 text-xs text-muted-foreground">
        <span>
          Page {page + 1} of {pages}
        </span>
        <div className="flex gap-1">
          <Button variant="outline" size="icon-sm" disabled={page === 0} onClick={() => setPage((p) => p - 1)} aria-label="Previous page">
            <ChevronLeft />
          </Button>
          <Button variant="outline" size="icon-sm" disabled={page + 1 >= pages} onClick={() => setPage((p) => p + 1)} aria-label="Next page">
            <ChevronRight />
          </Button>
        </div>
      </div>
    </PanelCard>
  );
}

export default function AlertsPage() {
  const qc = useQueryClient();
  const now = useNow(30_000);
  const { data } = useQuery({ queryKey: ["alerts"], queryFn: () => api.get<Overview>("/alerts"), refetchInterval: 15000 });
  const refresh = () => qc.invalidateQueries({ queryKey: ["alerts"] });
  const mute = useMutation({
    mutationFn: (minutes: number) => api.post("/alerts/mute", { minutes }),
    onSuccess: refresh,
    onError: (e) => toast.error(err(e, "Failed")),
  });
  if (!data) return <Skeleton className="h-64" />;
  const muted = data.mute_until > now;
  return (
    <>
      <PageHeader
        title="Alerts"
        description="Get told when something needs attention — before your users notice."
        actions={
          muted ? (
            <Button variant="outline" onClick={() => mute.mutate(0)}>
              <BellRing /> Resume alerts (muted until {formatTime(data.mute_until)})
            </Button>
          ) : (
            <NativeSelect
              aria-label="Mute alerts"
              className="h-8 w-44"
              value=""
              onChange={(e) => e.target.value && mute.mutate(Number(e.target.value))}
            >
              <option value="">Mute notifications…</option>
              <option value="60">for 1 hour</option>
              <option value="480">for 8 hours</option>
              <option value="1440">for 24 hours</option>
            </NativeSelect>
          )
        }
      />
      <div className="grid max-w-4xl gap-4">
        {data.active.length > 0 ? (
          <PanelCard title={`${data.active.length} active alert${data.active.length === 1 ? "" : "s"}`} bodyClassName="p-0">
            <ul className="divide-y text-[13px]">
              {data.active.map((a) => (
                <li key={a.key} className="flex flex-wrap items-start gap-3 px-4 py-2.5">
                  <Badge variant={sevVariant(a.severity)} className="capitalize">
                    {a.severity}
                  </Badge>
                  <span className="min-w-0 flex-1">
                    <span className="block font-medium">{a.message.split("\n")[0]}</span>
                    <span className="block text-xs text-muted-foreground">{a.message.split("\n").slice(1).join(" ")}</span>
                  </span>
                  <span className="text-xs text-muted-foreground">since {formatTime(a.since)}</span>
                </li>
              ))}
            </ul>
          </PanelCard>
        ) : (
          <p className="flex items-center gap-2 rounded-lg border bg-card px-4 py-3 text-[13px] text-emerald-700 dark:text-emerald-400">
            <CheckCircle2 className="size-4" /> Nothing needs attention right now.
          </p>
        )}
        <Channels data={data} refresh={refresh} />
        <Rules data={data} refresh={refresh} />
        <History />
      </div>
    </>
  );
}
