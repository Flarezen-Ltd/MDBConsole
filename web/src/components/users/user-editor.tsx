"use client";

import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { toast } from "sonner";
import { AlertTriangle, ChevronDown, Eye, EyeOff, Globe, Laptop, Loader2, Network, Plus, Shield, Trash2, Wand2, X } from "lucide-react";
import { api, ApiError } from "@/lib/api";
import type { Account, Database, Grant, Limits } from "@/lib/types";
import { generatePassword } from "@/lib/password";
import { cn } from "@/lib/utils";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { NativeSelect } from "@/components/ui/native-select";
import { Switch } from "@/components/ui/switch";
import { Sheet, SheetContent, SheetDescription, SheetTitle } from "@/components/ui/sheet";
import type { Credentials } from "@/components/databases/create-database";
import { DB_PRIVILEGES, GLOBAL_ONLY_PRIVILEGES, PRESETS, detectPreset, isLocalHost, type PresetId } from "./privileges";

const NO_LIMITS: Limits = { max_user_connections: 0, max_connections_per_hour: 0, max_queries_per_hour: 0, max_updates_per_hour: 0 };
const HOST_RE = /^[A-Za-z0-9.%_:\-/]{1,255}$/;
const USER_RE = /^[A-Za-z0-9_.-]{1,80}$/;

function Section({ title, description, children }: { title: string; description?: string; children: React.ReactNode }) {
  return (
    <section className="space-y-3">
      <div>
        <h3 className="text-[13px] font-semibold">{title}</h3>
        {description && <p className="text-xs text-muted-foreground">{description}</p>}
      </div>
      {children}
    </section>
  );
}

function GrantRow({ grant, databases, onChange, onRemove }: { grant: Grant; databases: string[]; onChange: (g: Grant) => void; onRemove: () => void }) {
  const preset = detectPreset(grant.privileges);
  const [custom, setCustom] = useState(preset === "custom");
  const global = grant.database === "*";
  const available = global ? [...DB_PRIVILEGES, ...GLOBAL_ONLY_PRIVILEGES] : DB_PRIVILEGES;
  const selectPreset = (id: PresetId) => {
    if (id === "custom") {
      setCustom(true);
      if (grant.privileges.includes("ALL")) onChange({ ...grant, privileges: [...DB_PRIVILEGES] });
      return;
    }
    setCustom(false);
    onChange({ ...grant, privileges: PRESETS.find((p) => p.id === id)!.privileges });
  };
  const togglePriv = (p: string) => {
    const has = grant.privileges.includes(p);
    onChange({ ...grant, privileges: has ? grant.privileges.filter((x) => x !== p) : [...grant.privileges.filter((x) => x !== "ALL"), p] });
  };
  return (
    <div className="space-y-3 rounded-md border p-3">
      <div className="grid gap-2 sm:grid-cols-[minmax(0,1fr)_minmax(0,1fr)_auto]">
        <NativeSelect value={grant.database} onChange={(e) => onChange({ ...grant, database: e.target.value })} aria-label="Database">
          <option value="*">All databases (global)</option>
          {databases.map((d) => (
            <option key={d} value={d}>
              {d}
            </option>
          ))}
        </NativeSelect>
        <NativeSelect value={custom ? "custom" : preset} onChange={(e) => selectPreset(e.target.value as PresetId)} aria-label="Access level">
          {PRESETS.map((p) => (
            <option key={p.id} value={p.id}>
              {p.label}
            </option>
          ))}
          <option value="custom">Custom…</option>
        </NativeSelect>
        <Button variant="ghost" size="icon" aria-label="Remove access" onClick={onRemove}>
          <Trash2 />
        </Button>
      </div>
      {!custom && <p className="text-xs text-muted-foreground">{PRESETS.find((p) => p.id === preset)?.hint}</p>}
      {custom && (
        <div className="flex flex-wrap gap-1.5">
          {available.map((p) => {
            const on = grant.privileges.includes(p) || grant.privileges.includes("ALL");
            return (
              <button
                key={p}
                type="button"
                onClick={() => togglePriv(p)}
                className={cn(
                  "rounded border px-1.5 py-0.5 font-mono text-[11px]",
                  on ? "border-primary bg-primary/10 text-primary" : "text-muted-foreground hover:text-foreground",
                  GLOBAL_ONLY_PRIVILEGES.includes(p) && !on && "border-dashed",
                )}
              >
                {p}
              </button>
            );
          })}
        </div>
      )}
      <label className="flex items-center gap-2 text-xs text-muted-foreground">
        <input type="checkbox" checked={grant.grant_option} onChange={(e) => onChange({ ...grant, grant_option: e.target.checked })} className="accent-[var(--primary)]" />
        Can grant these privileges to other users (WITH GRANT OPTION)
      </label>
      {global && grant.privileges.includes("ALL") && (
        <p className="flex gap-2 text-xs text-amber-700 dark:text-warning">
          <AlertTriangle className="size-3.5 shrink-0" /> Global full access makes this account a database administrator.
        </p>
      )}
    </div>
  );
}

function HostPicker({ hosts, onChange }: { hosts: string[]; onChange: (h: string[]) => void }) {
  const [custom, setCustom] = useState("");
  const add = (h: string) => {
    const v = h.trim();
    if (!v || hosts.includes(v)) return;
    onChange([...hosts, v]);
  };
  const quick = [
    { host: "localhost", label: "This server", icon: Laptop },
    { host: "%", label: "Any host", icon: Globe },
  ];
  return (
    <div className="space-y-2">
      <div className="flex flex-wrap gap-2">
        {quick.map((q) => (
          <Button key={q.host} type="button" variant="outline" size="sm" disabled={hosts.includes(q.host)} onClick={() => add(q.host)}>
            <q.icon /> {q.label}
          </Button>
        ))}
      </div>
      <div className="flex gap-2">
        <Input
          value={custom}
          onChange={(e) => setCustom(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === "Enter") {
              e.preventDefault();
              if (HOST_RE.test(custom)) {
                add(custom);
                setCustom("");
              }
            }
          }}
          placeholder="IP, subnet or hostname — 203.0.113.10, 10.0.0.%, 10.0.0.0/255.255.255.0"
          className="font-mono text-[13px]"
        />
        <Button
          type="button"
          variant="outline"
          disabled={!HOST_RE.test(custom)}
          onClick={() => {
            add(custom);
            setCustom("");
          }}
        >
          <Plus /> Add
        </Button>
      </div>
      {hosts.length > 0 && (
        <div className="flex flex-wrap gap-1.5">
          {hosts.map((h) => (
            <span key={h} className="inline-flex items-center gap-1 rounded-md border bg-muted/50 py-0.5 pr-1 pl-2 font-mono text-xs">
              {h}
              <button type="button" aria-label={`Remove ${h}`} onClick={() => onChange(hosts.filter((x) => x !== h))} className="rounded p-0.5 hover:bg-muted">
                <X className="size-3" />
              </button>
            </span>
          ))}
        </div>
      )}
    </div>
  );
}

/** Create (account = null) or edit an account in a side sheet. */
export function UserEditor({
  open,
  account,
  onClose,
  onCreated,
}: {
  open: boolean;
  account: Account | null;
  onClose: () => void;
  onCreated: (c: Credentials) => void;
}) {
  const qc = useQueryClient();
  const editing = !!account;
  const { data: dbs } = useQuery({ queryKey: ["databases"], queryFn: () => api.get<Database[]>("/databases") });
  const databases = (dbs ?? []).filter((d) => !d.system).map((d) => d.name);

  const [user, setUser] = useState(account?.user ?? "");
  const [hosts, setHosts] = useState<string[]>(account ? [account.host] : ["localhost"]);
  const [password, setPassword] = useState(editing ? "" : generatePassword());
  const [showPw, setShowPw] = useState(!editing);
  const [grants, setGrants] = useState<Grant[]>(account?.grants ?? []);
  // New users start with read/write on the first database once the list has loaded.
  const [seeded, setSeeded] = useState(editing);
  if (!seeded && dbs) {
    setSeeded(true);
    if (databases[0]) setGrants([{ database: databases[0], privileges: PRESETS[1].privileges, grant_option: false }]);
  }
  const [ssl, setSsl] = useState(account?.require_ssl ?? false);
  const [limits, setLimits] = useState<Limits>(account?.limits ?? NO_LIMITS);
  const [advanced, setAdvanced] = useState(!!account && (account.require_ssl || Object.values(account.limits).some((v) => v > 0)));

  const remote = hosts.filter((h) => !isLocalHost(h));
  const valid = USER_RE.test(user) && hosts.length > 0 && (editing ? password === "" || password.length >= 8 : password.length >= 8);

  const save = useMutation({
    mutationFn: async () => {
      if (!editing) {
        await api.post("/users", { user, hosts, password, require_ssl: ssl, limits, grants });
        return;
      }
      await api.post(`/users/${encodeURIComponent(account!.user)}/${encodeURIComponent(account!.host)}`, {
        password: password || undefined,
        require_ssl: ssl,
        limits,
        grants,
        new_host: hosts[0] !== account!.host ? hosts[0] : undefined,
      });
    },
    onSuccess: () => {
      toast.success(editing ? `Updated ${user}@${hosts[0]}` : `Created ${user} for ${hosts.length} host${hosts.length > 1 ? "s" : ""}`);
      qc.invalidateQueries({ queryKey: ["users"] });
      if (!editing) onCreated({ user, host: hosts.join(", "), password });
      else if (password) onCreated({ user, host: hosts[0], password });
      onClose();
    },
    onError: (e) => toast.error(e instanceof ApiError ? e.message : "Save failed"),
  });

  return (
    <Sheet open={open} onOpenChange={(o) => !o && onClose()}>
      <SheetContent className="w-full gap-0 p-0 sm:max-w-xl">
        <div className="border-b px-5 py-4">
          <SheetTitle>{editing ? `Edit ${account!.user}@${account!.host}` : "New database user"}</SheetTitle>
          <SheetDescription>{editing ? "Changes apply immediately." : "Create an account and choose what it can access."}</SheetDescription>
        </div>
        <form
          id="user-form"
          className="flex-1 space-y-6 overflow-y-auto px-5 py-5"
          onSubmit={(e) => {
            e.preventDefault();
            if (valid) save.mutate();
          }}
        >
          <Section title="Account">
            <div className="space-y-1.5">
              <Label htmlFor="u-name" className="text-[13px]">
                Username
              </Label>
              <Input id="u-name" value={user} onChange={(e) => setUser(e.target.value)} disabled={editing} className="font-mono" placeholder="app_user" autoFocus={!editing} />
              {user && !USER_RE.test(user) && <p className="text-xs text-destructive">Letters, digits, _, . and - only.</p>}
            </div>
            <div className="space-y-1.5">
              <Label htmlFor="u-pass" className="text-[13px]">
                Password {editing && <span className="font-normal text-muted-foreground">(leave empty to keep the current one)</span>}
              </Label>
              <div className="flex gap-2">
                <div className="relative flex-1">
                  <Input
                    id="u-pass"
                    type={showPw ? "text" : "password"}
                    value={password}
                    onChange={(e) => setPassword(e.target.value)}
                    className="pr-9 font-mono"
                    autoComplete="new-password"
                    spellCheck={false}
                  />
                  <button type="button" aria-label={showPw ? "Hide password" : "Show password"} onClick={() => setShowPw((v) => !v)} className="absolute top-1/2 right-2 -translate-y-1/2 text-muted-foreground hover:text-foreground">
                    {showPw ? <EyeOff className="size-4" /> : <Eye className="size-4" />}
                  </button>
                </div>
                <Button
                  type="button"
                  variant="outline"
                  onClick={() => {
                    setPassword(generatePassword());
                    setShowPw(true);
                  }}
                >
                  <Wand2 /> Generate
                </Button>
              </div>
              {password && password.length < 8 && <p className="text-xs text-destructive">At least 8 characters.</p>}
            </div>
          </Section>

          <Section title={editing ? "Host" : "Allowed hosts"} description="Where this user may connect from. One account is created per host.">
            {editing ? (
              <Input value={hosts[0]} onChange={(e) => setHosts([e.target.value])} className="font-mono" />
            ) : (
              <HostPicker hosts={hosts} onChange={setHosts} />
            )}
            {hosts.includes("%") && (
              <p className="flex gap-2 rounded-md border border-warning/40 bg-warning/10 p-2.5 text-xs">
                <AlertTriangle className="size-4 shrink-0 text-amber-600 dark:text-warning" />
                &quot;%&quot; accepts connections from any IP address. Keep port 3306 restricted in the firewall.
              </p>
            )}
            {remote.length > 0 && !hosts.includes("%") && (
              <p className="flex gap-2 rounded-md border bg-muted/40 p-2.5 text-xs text-muted-foreground">
                <Network className="size-4 shrink-0" />
                Port 3306 is closed in the firewall by default. Allow {remote.join(", ")} on the Firewall page so this user can connect remotely.
              </p>
            )}
          </Section>

          <Section title="Database access" description="Pick a level per database, or Custom for individual privileges.">
            <div className="space-y-2">
              {grants.map((g, i) => (
                <GrantRow
                  key={i}
                  grant={g}
                  databases={databases}
                  onChange={(ng) => setGrants((gs) => gs.map((x, j) => (j === i ? ng : x)))}
                  onRemove={() => setGrants((gs) => gs.filter((_, j) => j !== i))}
                />
              ))}
              {grants.length === 0 && <p className="rounded-md border border-dashed p-3 text-center text-xs text-muted-foreground">No access yet — the user can log in but see nothing.</p>}
              <Button
                type="button"
                variant="outline"
                size="sm"
                onClick={() =>
                  setGrants((gs) => [...gs, { database: databases.find((d) => !gs.some((g) => g.database === d)) ?? "*", privileges: PRESETS[0].privileges, grant_option: false }])
                }
              >
                <Plus /> Add access
              </Button>
            </div>
          </Section>

          <section>
            <button type="button" onClick={() => setAdvanced((v) => !v)} className="flex w-full items-center gap-2 text-[13px] font-semibold">
              <Shield className="size-4 text-muted-foreground" /> Security & limits
              <ChevronDown className={cn("ml-auto size-4 text-muted-foreground transition-transform", advanced && "rotate-180")} />
            </button>
            {advanced && (
              <div className="mt-3 space-y-3">
                <label className="flex items-start justify-between gap-4 rounded-md border p-3">
                  <span>
                    <span className="block text-[13px] font-medium">Require SSL/TLS</span>
                    <span className="block text-xs text-muted-foreground">Reject unencrypted connections for this account.</span>
                  </span>
                  <Switch checked={ssl} onCheckedChange={setSsl} />
                </label>
                <div className="grid gap-3 sm:grid-cols-2">
                  {(
                    [
                      ["max_user_connections", "Max simultaneous connections"],
                      ["max_connections_per_hour", "Connections per hour"],
                      ["max_queries_per_hour", "Queries per hour"],
                      ["max_updates_per_hour", "Updates per hour"],
                    ] as const
                  ).map(([k, label]) => (
                    <div key={k} className="space-y-1">
                      <Label className="text-xs text-muted-foreground">{label}</Label>
                      <Input
                        type="number"
                        min={0}
                        value={limits[k]}
                        onChange={(e) => setLimits({ ...limits, [k]: Math.max(0, Number(e.target.value) || 0) })}
                        className="tabular-nums"
                      />
                    </div>
                  ))}
                </div>
                <p className="text-xs text-muted-foreground">0 means unlimited.</p>
              </div>
            )}
          </section>
        </form>
        <div className="flex justify-end gap-2 border-t px-5 py-3">
          <Button variant="outline" onClick={onClose}>
            Cancel
          </Button>
          <Button type="submit" form="user-form" disabled={!valid || save.isPending}>
            {save.isPending && <Loader2 className="animate-spin" />} {editing ? "Save changes" : "Create user"}
          </Button>
        </div>
      </SheetContent>
    </Sheet>
  );
}
