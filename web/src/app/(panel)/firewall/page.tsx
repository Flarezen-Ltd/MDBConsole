"use client";

import { useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { CheckCircle2, Database, Globe, Loader2, Lock, Shield, ShieldOff, Trash2, XCircle } from "lucide-react";
import { api } from "@/lib/api";
import type { FwMariaDb, FwRule } from "@/lib/types";
import { cn } from "@/lib/utils";
import { PageHeader } from "@/components/panel/page-header";
import { PanelCard } from "@/components/panel/panel-card";
import { AddRule } from "@/components/firewall/add-rule";
import { PendingBanner } from "@/components/firewall/pending-banner";
import { useFirewall, useFirewallChange } from "@/components/firewall/hooks";
import { Button } from "@/components/ui/button";
import { Skeleton } from "@/components/ui/skeleton";
import { Switch } from "@/components/ui/switch";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";

const ACTION_STYLE: Record<FwRule["action"], string> = {
  allow: "border-primary/30 bg-primary/10 text-primary",
  limit: "border-sky-500/30 bg-sky-500/10 text-sky-700 dark:text-sky-400",
  deny: "border-destructive/30 bg-destructive/10 text-destructive",
  reject: "border-destructive/30 bg-destructive/10 text-destructive",
};

function RuleRow({ r, onDelete, busy }: { r: FwRule; onDelete: () => void; busy: boolean }) {
  return (
    <tr className="hover:bg-muted/40">
      <td className="px-4 py-2.5">
        <span className={cn("rounded border px-1.5 py-px text-[11px] font-semibold uppercase", ACTION_STYLE[r.action])}>{r.action}</span>
      </td>
      <td className="px-3 py-2.5 font-mono">
        {r.service ? (
          <span>service:{r.service}</span>
        ) : (
          <>
            {r.port ?? <span className="text-muted-foreground">all ports</span>}
            {r.proto !== "any" && <span className="text-muted-foreground">/{r.proto}</span>}
          </>
        )}
        {r.protects && (
          <span className="ml-2 inline-flex items-center gap-0.5 rounded border px-1 py-px font-sans text-[10px] text-muted-foreground">
            <Lock className="size-2.5" /> {r.protects}
          </span>
        )}
      </td>
      <td className="px-3 py-2.5 font-mono">{r.source ?? <span className="font-sans text-muted-foreground">Anywhere</span>}</td>
      <td className="px-3 py-2.5 text-xs text-muted-foreground">{[r.v4 && "IPv4", r.v6 && "IPv6"].filter(Boolean).join(" + ")}</td>
      <td className="max-w-56 truncate px-3 py-2.5 text-muted-foreground">{r.comment ?? "—"}</td>
      <td className="px-3 py-2.5 pr-4 text-right">
        <Button variant="ghost" size="icon-xs" aria-label="Delete rule" disabled={busy} onClick={onDelete}>
          <Trash2 />
        </Button>
      </td>
    </tr>
  );
}

function MariaDbAccess({ backend }: { backend: "ufw" | "firewalld" }) {
  const { data } = useQuery({ queryKey: ["firewall-mariadb"], queryFn: () => api.get<FwMariaDb>("/firewall/mariadb"), refetchInterval: 15_000 });
  const allow = useFirewallChange<{ action: "allow"; proto: "tcp"; port: string; source: string; comment: string }>(
    "/firewall/rules",
    (v) => `3306 opened for ${v.source}`,
  );
  return (
    <PanelCard
      title={
        <span className="flex items-center gap-2">
          <Database className="size-4 text-primary" /> MariaDB access (port 3306)
        </span>
      }
      description="Remote database users and whether the firewall lets them in"
      action={<AddRule backend={backend} trigger={<Button variant="outline" size="sm">Allow an IP</Button>} />}
    >
      {!data ? (
        <Skeleton className="h-24" />
      ) : (
        <div className="space-y-3">
          {data.open_to_anyone ? (
            <p className="flex gap-2 rounded-md border border-warning/40 bg-warning/10 p-2.5 text-xs">
              <Globe className="size-4 shrink-0 text-amber-600 dark:text-warning" /> Port 3306 is open to the whole internet.
            </p>
          ) : (
            <p className="flex gap-2 rounded-md border bg-muted/40 p-2.5 text-xs text-muted-foreground">
              <Shield className="size-4 shrink-0 text-primary" /> Closed by default — only the sources below can connect.
            </p>
          )}
          <div>
            <p className="mb-1.5 text-xs font-medium text-muted-foreground">Allowed sources</p>
            {data.rules.filter((r) => r.action === "allow" || r.action === "limit").length === 0 ? (
              <p className="text-xs text-muted-foreground">None</p>
            ) : (
              <div className="flex flex-wrap gap-1.5">
                {data.rules
                  .filter((r) => r.action === "allow" || r.action === "limit")
                  .map((r) => (
                    <span key={r.id} className="rounded-md border bg-muted/50 px-2 py-0.5 font-mono text-xs">
                      {r.source ?? "anywhere"}
                    </span>
                  ))}
              </div>
            )}
          </div>
          <div>
            <p className="mb-1.5 text-xs font-medium text-muted-foreground">Remote database users</p>
            {data.hosts.length === 0 ? (
              <p className="text-xs text-muted-foreground">No users with remote hosts.</p>
            ) : (
              <ul className="divide-y rounded-md border">
                {data.hosts.map((h) => (
                  <li key={`${h.user}@${h.host}`} className="flex items-center gap-2 px-3 py-2 text-[13px]">
                    {h.allowed ? <CheckCircle2 className="size-4 shrink-0 text-primary" /> : <XCircle className="size-4 shrink-0 text-muted-foreground" />}
                    <span className="min-w-0 flex-1 truncate font-mono">
                      {h.user}
                      <span className="text-muted-foreground">@{h.host}</span>
                    </span>
                    {h.allowed ? (
                      <span className="text-xs text-muted-foreground">can connect</span>
                    ) : h.cidr ? (
                      <Button
                        variant="outline"
                        size="xs"
                        disabled={allow.isPending}
                        onClick={() => allow.mutate({ action: "allow", proto: "tcp", port: "3306", source: h.cidr!, comment: `MariaDB ${h.user}` })}
                      >
                        {allow.isPending && allow.variables?.source === h.cidr && <Loader2 className="animate-spin" />} Allow {h.cidr}
                      </Button>
                    ) : (
                      <span className="text-xs text-muted-foreground" title="Hostnames and % can't be turned into a firewall rule">
                        add manually
                      </span>
                    )}
                  </li>
                ))}
              </ul>
            )}
          </div>
        </div>
      )}
    </PanelCard>
  );
}

export default function FirewallPage() {
  const { data: fw, isLoading } = useFirewall();
  const [confirmDisable, setConfirmDisable] = useState(false);
  const [toDelete, setToDelete] = useState<FwRule | null>(null);
  const del = useFirewallChange<{ id: string }>("/firewall/rules/delete", () => "Rule deleted");
  const enable = useFirewallChange<{ enabled: boolean }>("/firewall/enabled", (v) => (v.enabled ? "Firewall enabled" : "Firewall disabled"));
  const policy = useFirewallChange<{ allow: boolean }>("/firewall/default", (v) => `Default incoming policy: ${v.allow ? "allow" : "deny"}`);
  const locked = !!fw?.pending;

  return (
    <>
      <PageHeader
        title="Firewall"
        description={fw ? `${fw.backend === "ufw" ? "UFW" : `firewalld${fw.zone ? ` · zone ${fw.zone}` : ""}`} · your IP ${fw.client_ip ?? "unknown"}` : "Loading…"}
        actions={fw?.installed ? <AddRule backend={fw.backend} /> : undefined}
      />

      {fw?.pending && <PendingBanner key={fw.pending.token} pending={fw.pending} />}

      {isLoading || !fw ? (
        <Skeleton className="h-80 rounded-lg" />
      ) : !fw.installed ? (
        <div className="rounded-lg border bg-card p-10 text-center text-[13px]">{fw.backend} is not installed on this server.</div>
      ) : (
        <div className="space-y-4">
          <div className="grid gap-4 md:grid-cols-3">
            <section className="flex items-center gap-3 rounded-lg border bg-card p-4">
              <span className={cn("grid size-10 place-items-center rounded-md", fw.enabled ? "bg-primary/10 text-primary" : "bg-destructive/10 text-destructive")}>
                {fw.enabled ? <Shield className="size-5" /> : <ShieldOff className="size-5" />}
              </span>
              <div className="min-w-0 flex-1">
                <p className="text-xs text-muted-foreground">Firewall</p>
                <p className="text-sm font-semibold">{fw.enabled ? "Active" : "Disabled"}</p>
              </div>
              <Switch
                checked={fw.enabled}
                disabled={locked || enable.isPending}
                onCheckedChange={(v) => (v ? enable.mutate({ enabled: true }) : setConfirmDisable(true))}
                aria-label="Firewall enabled"
              />
            </section>
            <section className="flex items-center gap-3 rounded-lg border bg-card p-4">
              <div className="min-w-0 flex-1">
                <p className="text-xs text-muted-foreground">Default for incoming traffic</p>
                <p className="text-sm font-semibold">{fw.default_incoming_allow ? "Allow (not recommended)" : "Deny"}</p>
              </div>
              <Button
                variant="outline"
                size="sm"
                disabled={locked || policy.isPending}
                onClick={() => policy.mutate({ allow: !fw.default_incoming_allow })}
              >
                Set to {fw.default_incoming_allow ? "deny" : "allow"}
              </Button>
            </section>
            <section className="rounded-lg border bg-card p-4">
              <p className="text-xs text-muted-foreground">Protected ports</p>
              <div className="mt-1.5 flex flex-wrap gap-1.5">
                {fw.protected.map((p) => (
                  <span key={`${p.label}-${p.port}`} className="inline-flex items-center gap-1 rounded-md border bg-muted/50 px-2 py-0.5 text-xs">
                    <Lock className="size-3 text-muted-foreground" /> {p.label} <span className="font-mono">{p.port}</span>
                  </span>
                ))}
              </div>
              <p className="mt-1.5 text-[11px] text-muted-foreground">Changes to these need confirmation and auto-revert after 60s.</p>
            </section>
          </div>

          <div className="grid gap-4 xl:grid-cols-[minmax(0,1fr)_24rem]">
            <section className="min-w-0 rounded-lg border bg-card">
              <header className="flex items-center justify-between border-b px-4 py-3">
                <h2 className="text-sm font-medium">Rules</h2>
                <span className="text-xs text-muted-foreground">Evaluated top to bottom · first match wins</span>
              </header>
              {fw.rules_with_ids.length === 0 ? (
                <p className="px-4 py-10 text-center text-[13px] text-muted-foreground">No rules. Incoming traffic follows the default policy.</p>
              ) : (
                <div className="overflow-x-auto">
                  <table className="w-full text-[13px]">
                    <thead>
                      <tr className="border-b text-left text-xs text-muted-foreground">
                        <th className="px-4 py-2 font-medium">Action</th>
                        <th className="px-3 py-2 font-medium">Port</th>
                        <th className="px-3 py-2 font-medium">Source</th>
                        <th className="px-3 py-2 font-medium">Family</th>
                        <th className="px-3 py-2 font-medium">Comment</th>
                        <th />
                      </tr>
                    </thead>
                    <tbody className="divide-y">
                      {fw.rules_with_ids.map((r) => (
                        <RuleRow key={r.id} r={r} busy={locked || del.isPending} onDelete={() => setToDelete(r)} />
                      ))}
                    </tbody>
                  </table>
                </div>
              )}
            </section>
            <MariaDbAccess backend={fw.backend} />
          </div>
        </div>
      )}

      <Dialog open={!!toDelete} onOpenChange={(o) => !o && setToDelete(null)}>
        <DialogContent>
          <DialogHeader>
            <DialogTitle>Delete this rule?</DialogTitle>
            <DialogDescription>
              {toDelete && `${toDelete.action} ${toDelete.port ?? "all ports"} from ${toDelete.source ?? "anywhere"}`}
              {toDelete?.protects && ` — this rule keeps ${toDelete.protects} reachable. You'll be asked to confirm, and it reverts automatically if you lose access.`}
            </DialogDescription>
          </DialogHeader>
          <DialogFooter>
            <Button variant="outline" onClick={() => setToDelete(null)}>
              Cancel
            </Button>
            <Button variant="destructive" disabled={del.isPending} onClick={() => toDelete && del.mutate({ id: toDelete.id }, { onSettled: () => setToDelete(null) })}>
              {del.isPending && <Loader2 className="animate-spin" />} Delete rule
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>

      <Dialog open={confirmDisable} onOpenChange={setConfirmDisable}>
        <DialogContent>
          <DialogHeader>
            <DialogTitle>Disable the firewall?</DialogTitle>
            <DialogDescription>Every port on this server — including MariaDB 3306 — becomes reachable from the internet.</DialogDescription>
          </DialogHeader>
          <DialogFooter>
            <Button variant="outline" onClick={() => setConfirmDisable(false)}>
              Cancel
            </Button>
            <Button variant="destructive" onClick={() => enable.mutate({ enabled: false }, { onSettled: () => setConfirmDisable(false) })}>
              Disable firewall
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>
    </>
  );
}
