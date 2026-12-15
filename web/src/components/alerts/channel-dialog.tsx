"use client";

import { useState } from "react";
import { useMutation } from "@tanstack/react-query";
import { toast } from "sonner";
import { Loader2, Send } from "lucide-react";
import { api, ApiError } from "@/lib/api";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { Switch } from "@/components/ui/switch";
import { NativeSelect } from "@/components/ui/native-select";
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog";

export interface Channel {
  id: number;
  name: string;
  kind: "email" | "webhook" | "telegram";
  min_severity: "info" | "warning" | "critical";
  enabled: boolean;
  config: Record<string, unknown>;
}

const err = (e: unknown, f: string) => (e instanceof ApiError ? e.message : f);
const str = (v: unknown, d = "") => (typeof v === "string" ? v : typeof v === "number" ? String(v) : d);

/** Create or edit a notification channel; secrets left empty on edit keep their stored value. */
export function ChannelDialog({ open, channel, onClose, onSaved }: { open: boolean; channel: Channel | null; onClose: () => void; onSaved: () => void }) {
  const c = channel?.config ?? {};
  const [kind, setKind] = useState<Channel["kind"]>(channel?.kind ?? "webhook");
  const [name, setName] = useState(channel?.name ?? "");
  const [minSeverity, setMinSeverity] = useState(channel?.min_severity ?? "warning");
  const [enabled, setEnabled] = useState(channel?.enabled ?? true);
  // email
  const [host, setHost] = useState(str(c.host));
  const [port, setPort] = useState(str(c.port, "587"));
  const [security, setSecurity] = useState(str(c.security, "starttls"));
  const [username, setUsername] = useState(str(c.username));
  const [password, setPassword] = useState("");
  const [from, setFrom] = useState(str(c.from));
  const [to, setTo] = useState(Array.isArray(c.to) ? (c.to as string[]).join(", ") : "");
  // webhook
  const [url, setUrl] = useState("");
  const [format, setFormat] = useState(str(c.format, "json"));
  // telegram
  const [botToken, setBotToken] = useState("");
  const [chatId, setChatId] = useState(str(c.chat_id));

  const editing = !!channel;
  const config = () => {
    if (kind === "email")
      return { kind, host: host.trim(), port: Number(port), security, username, password, from: from.trim(), to: to.split(/[,\s]+/).filter(Boolean) };
    if (kind === "webhook") return { kind, url: url.trim(), format };
    return { kind, bot_token: botToken.trim(), chat_id: chatId.trim() };
  };

  const test = useMutation({
    mutationFn: () => api.post(editing ? `/alerts/channels/${channel!.id}/test-edit` : "/alerts/channels/test", config()),
    onSuccess: () => toast.success("Test message sent — check the destination"),
    onError: (e) => toast.error(err(e, "Test failed")),
  });
  const save = useMutation({
    mutationFn: () => api.post(editing ? `/alerts/channels/${channel!.id}` : "/alerts/channels", { name, min_severity: minSeverity, enabled, config: config() }),
    onSuccess: () => {
      toast.success("Channel saved");
      onSaved();
    },
    onError: (e) => toast.error(err(e, "Could not save")),
  });

  return (
    <Dialog open={open} onOpenChange={(o) => !o && onClose()}>
      <DialogContent className="sm:max-w-lg">
        <DialogHeader>
          <DialogTitle>{editing ? "Edit channel" : "Add a notification channel"}</DialogTitle>
          <DialogDescription>Alerts are sent to every enabled channel whose minimum severity they reach.</DialogDescription>
        </DialogHeader>
        <form
          className="space-y-4"
          onSubmit={(e) => {
            e.preventDefault();
            save.mutate();
          }}
        >
          <div className="grid gap-3 sm:grid-cols-2">
            <div className="space-y-1.5">
              <Label htmlFor="ch-kind">Type</Label>
              <NativeSelect id="ch-kind" value={kind} onChange={(e) => setKind(e.target.value as Channel["kind"])} disabled={editing}>
                <option value="webhook">Webhook (Slack, Discord, any URL)</option>
                <option value="email">Email (SMTP)</option>
                <option value="telegram">Telegram</option>
              </NativeSelect>
            </div>
            <div className="space-y-1.5">
              <Label htmlFor="ch-name">Name</Label>
              <Input id="ch-name" value={name} onChange={(e) => setName(e.target.value)} placeholder="Ops team" required />
            </div>
          </div>

          {kind === "webhook" && (
            <div className="space-y-3">
              <div className="space-y-1.5">
                <Label htmlFor="wh-url">Webhook URL {editing && <span className="text-muted-foreground">(leave empty to keep)</span>}</Label>
                <Input id="wh-url" value={url} onChange={(e) => setUrl(e.target.value)} placeholder="https://hooks.slack.com/services/…" required={!editing} autoComplete="off" />
              </div>
              <div className="space-y-1.5">
                <Label htmlFor="wh-fmt">Format</Label>
                <NativeSelect id="wh-fmt" value={format} onChange={(e) => setFormat(e.target.value)}>
                  <option value="json">Generic JSON</option>
                  <option value="slack">Slack</option>
                  <option value="discord">Discord</option>
                </NativeSelect>
              </div>
            </div>
          )}

          {kind === "email" && (
            <div className="space-y-3">
              <div className="grid gap-3 sm:grid-cols-[1fr_6rem_9rem]">
                <div className="space-y-1.5">
                  <Label htmlFor="em-host">SMTP server</Label>
                  <Input id="em-host" value={host} onChange={(e) => setHost(e.target.value)} placeholder="smtp.example.com" required />
                </div>
                <div className="space-y-1.5">
                  <Label htmlFor="em-port">Port</Label>
                  <Input id="em-port" inputMode="numeric" value={port} onChange={(e) => setPort(e.target.value)} required />
                </div>
                <div className="space-y-1.5">
                  <Label htmlFor="em-sec">Security</Label>
                  <NativeSelect id="em-sec" value={security} onChange={(e) => setSecurity(e.target.value)}>
                    <option value="starttls">STARTTLS (587)</option>
                    <option value="tls">TLS (465)</option>
                    <option value="none">None (25)</option>
                  </NativeSelect>
                </div>
              </div>
              <div className="grid gap-3 sm:grid-cols-2">
                <div className="space-y-1.5">
                  <Label htmlFor="em-user">Username</Label>
                  <Input id="em-user" value={username} onChange={(e) => setUsername(e.target.value)} autoComplete="off" />
                </div>
                <div className="space-y-1.5">
                  <Label htmlFor="em-pass">Password {editing && c.has_password === true && <span className="text-muted-foreground">(saved)</span>}</Label>
                  <Input id="em-pass" type="password" value={password} onChange={(e) => setPassword(e.target.value)} autoComplete="new-password" />
                </div>
              </div>
              <div className="grid gap-3 sm:grid-cols-2">
                <div className="space-y-1.5">
                  <Label htmlFor="em-from">From</Label>
                  <Input id="em-from" type="email" value={from} onChange={(e) => setFrom(e.target.value)} placeholder="alerts@example.com" required />
                </div>
                <div className="space-y-1.5">
                  <Label htmlFor="em-to">To (comma separated)</Label>
                  <Input id="em-to" value={to} onChange={(e) => setTo(e.target.value)} placeholder="ops@example.com" required />
                </div>
              </div>
            </div>
          )}

          {kind === "telegram" && (
            <div className="grid gap-3 sm:grid-cols-2">
              <div className="space-y-1.5">
                <Label htmlFor="tg-token">Bot token {editing && <span className="text-muted-foreground">(leave empty to keep)</span>}</Label>
                <Input id="tg-token" type="password" value={botToken} onChange={(e) => setBotToken(e.target.value)} placeholder="123456:ABC…" required={!editing} autoComplete="off" />
              </div>
              <div className="space-y-1.5">
                <Label htmlFor="tg-chat">Chat ID</Label>
                <Input id="tg-chat" value={chatId} onChange={(e) => setChatId(e.target.value)} placeholder="-1001234567890" required />
              </div>
            </div>
          )}

          <div className="grid items-end gap-3 sm:grid-cols-2">
            <div className="space-y-1.5">
              <Label htmlFor="ch-sev">Send alerts of at least</Label>
              <NativeSelect id="ch-sev" value={minSeverity} onChange={(e) => setMinSeverity(e.target.value as Channel["min_severity"])}>
                <option value="info">Info (everything)</option>
                <option value="warning">Warning and critical</option>
                <option value="critical">Critical only</option>
              </NativeSelect>
            </div>
            <label className="flex items-center gap-2 pb-2 text-[13px]">
              <Switch checked={enabled} onCheckedChange={setEnabled} /> Enabled
            </label>
          </div>

          <DialogFooter className="gap-2">
            <Button type="button" variant="outline" onClick={() => test.mutate()} disabled={test.isPending}>
              {test.isPending ? <Loader2 className="animate-spin" /> : <Send />} Send test
            </Button>
            <Button type="submit" disabled={save.isPending}>
              {save.isPending && <Loader2 className="animate-spin" />} Save
            </Button>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  );
}
