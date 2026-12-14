"use client";

import Link from "next/link";
import { useMemo, useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { toast } from "sonner";
import { Globe, Loader2, Lock, LockOpen, MoreHorizontal, Pencil, Plus, Search, ShieldCheck, Trash2, UserRound, Users as UsersIcon } from "lucide-react";
import { api, ApiError } from "@/lib/api";
import type { Account } from "@/lib/types";
import { cn } from "@/lib/utils";
import { useMariaDbStatus } from "@/hooks/use-mariadb";
import { PageHeader } from "@/components/panel/page-header";
import { UserEditor } from "@/components/users/user-editor";
import { presetLabel } from "@/components/users/privileges";
import { CredentialsDialog, type Credentials } from "@/components/databases/create-database";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Skeleton } from "@/components/ui/skeleton";
import { Switch } from "@/components/ui/switch";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";

const key = (a: Account) => `${a.user}@${a.host}`;

function AccessSummary({ a }: { a: Account }) {
  if (!a.grants.length && !a.other_grants.length) return <span className="text-xs text-muted-foreground">No privileges</span>;
  return (
    <div className="flex flex-wrap gap-1">
      {a.grants.map((g) => (
        <span
          key={g.database}
          className={cn(
            "inline-flex items-center gap-1 rounded border px-1.5 py-px text-[11px]",
            g.database === "*" ? "border-warning/40 bg-warning/10 text-amber-700 dark:text-warning" : "bg-muted/50",
          )}
          title={g.privileges.join(", ")}
        >
          <span className="font-mono">{g.database === "*" ? "*.*" : g.database}</span>
          <span className="text-muted-foreground">· {presetLabel(g.privileges)}</span>
        </span>
      ))}
      {a.other_grants.length > 0 && <span className="rounded border px-1.5 py-px text-[11px] text-muted-foreground">+{a.other_grants.length} table-level</span>}
    </div>
  );
}

export default function UsersPage() {
  const qc = useQueryClient();
  const { data: status } = useMariaDbStatus(15_000);
  const running = status?.service.active_state === "active";
  const [q, setQ] = useState("");
  const [showSystem, setShowSystem] = useState(false);
  const [editor, setEditor] = useState<{ account: Account | null } | null>(null);
  const [toDelete, setToDelete] = useState<Account | null>(null);
  const [creds, setCreds] = useState<Credentials | null>(null);

  const { data, isLoading, error } = useQuery({ queryKey: ["users"], queryFn: () => api.get<Account[]>("/users"), enabled: running });
  const rows = useMemo(
    () => (data ?? []).filter((a) => (showSystem || !a.protected) && `${a.user}@${a.host}`.toLowerCase().includes(q.trim().toLowerCase())),
    [data, q, showSystem],
  );

  const lock = useMutation({
    mutationFn: (a: Account) => api.post(`/users/${encodeURIComponent(a.user)}/${encodeURIComponent(a.host)}`, { locked: !a.locked }),
    onSuccess: (_d, a) => {
      toast.success(`${key(a)} ${a.locked ? "unlocked" : "locked"}`);
      qc.invalidateQueries({ queryKey: ["users"] });
    },
    onError: (e) => toast.error(e instanceof ApiError ? e.message : "Failed"),
  });
  const del = useMutation({
    mutationFn: (a: Account) => api.del(`/users/${encodeURIComponent(a.user)}/${encodeURIComponent(a.host)}`),
    onSuccess: (_d, a) => {
      toast.success(`${key(a)} deleted`);
      setToDelete(null);
      qc.invalidateQueries({ queryKey: ["users"] });
    },
    onError: (e) => toast.error(e instanceof ApiError ? e.message : "Failed"),
  });

  return (
    <>
      <PageHeader
        title="Users & Access"
        description="Database accounts, where they can connect from and what they can do."
        actions={
          running ? (
            <Button onClick={() => setEditor({ account: null })}>
              <Plus /> New user
            </Button>
          ) : undefined
        }
      />
      {status && !running ? (
        <div className="flex flex-col items-center gap-3 rounded-lg border bg-card px-4 py-14 text-center">
          <UsersIcon className="size-6 text-muted-foreground" />
          <p className="text-sm font-medium">{status.installed ? "MariaDB is not running" : "MariaDB is not installed"}</p>
          <Button nativeButton={false} render={<Link href="/mariadb" />}>
            Go to MariaDB Server
          </Button>
        </div>
      ) : (
        <section className="rounded-lg border bg-card">
          <header className="flex flex-wrap items-center gap-3 border-b px-4 py-3">
            <div className="relative min-w-52 flex-1 sm:max-w-xs">
              <Search className="absolute top-1/2 left-2.5 size-3.5 -translate-y-1/2 text-muted-foreground" />
              <Input value={q} onChange={(e) => setQ(e.target.value)} placeholder="Filter user@host…" className="pl-8" />
            </div>
            <label className="ml-auto flex items-center gap-2 text-xs text-muted-foreground">
              <Switch size="sm" checked={showSystem} onCheckedChange={setShowSystem} /> Show system accounts
            </label>
          </header>
          {error ? (
            <p className="p-4 text-[13px] text-destructive">{(error as Error).message}</p>
          ) : isLoading || !data ? (
            <div className="space-y-2 p-4">
              {Array.from({ length: 3 }).map((_, i) => (
                <Skeleton key={i} className="h-12" />
              ))}
            </div>
          ) : rows.length === 0 ? (
            <div className="flex flex-col items-center gap-2 px-4 py-12 text-center">
              <p className="text-[13px] font-medium">{q ? "No users match" : "No database users yet"}</p>
              {!q && <p className="text-xs text-muted-foreground">Applications should connect with their own least-privileged user, never root.</p>}
            </div>
          ) : (
            <ul className="divide-y">
              {rows.map((a) => (
                <li key={key(a)} className={cn("flex flex-col gap-2 px-4 py-3 sm:flex-row sm:items-center", a.locked && "opacity-60")}>
                  <div className="flex min-w-0 items-center gap-3 sm:w-72 sm:shrink-0">
                    <span className={cn("grid size-8 shrink-0 place-items-center rounded-full", a.protected ? "bg-muted text-muted-foreground" : "bg-primary/10 text-primary")}>
                      {a.protected ? <ShieldCheck className="size-4" /> : <UserRound className="size-4" />}
                    </span>
                    <div className="min-w-0">
                      <p className="truncate font-mono text-[13px] font-medium">
                        {a.user}
                        <span className="text-muted-foreground">@{a.host}</span>
                      </p>
                      <p className="flex flex-wrap items-center gap-1.5 text-[11px] text-muted-foreground">
                        {a.plugin || "password"}
                        {a.protected && <span className="rounded border px-1 py-px">system</span>}
                        {a.locked && (
                          <span className="inline-flex items-center gap-0.5 rounded border border-destructive/30 px-1 py-px text-destructive">
                            <Lock className="size-2.5" /> locked
                          </span>
                        )}
                        {a.require_ssl && <span className="rounded border border-primary/30 px-1 py-px text-primary">SSL</span>}
                        {a.host === "%" && (
                          <span className="inline-flex items-center gap-0.5 rounded border border-warning/40 px-1 py-px text-amber-700 dark:text-warning">
                            <Globe className="size-2.5" /> any host
                          </span>
                        )}
                        {a.limits.max_user_connections > 0 && <span className="rounded border px-1 py-px">max {a.limits.max_user_connections} conn</span>}
                      </p>
                    </div>
                  </div>
                  <div className="min-w-0 flex-1">
                    <AccessSummary a={a} />
                  </div>
                  {!a.protected && (
                    <div className="flex shrink-0 gap-1 self-end sm:self-auto">
                      <Button variant="ghost" size="sm" onClick={() => setEditor({ account: a })}>
                        <Pencil /> Edit
                      </Button>
                      <DropdownMenu>
                        <DropdownMenuTrigger render={<Button variant="ghost" size="icon-sm" aria-label={`More actions for ${key(a)}`} />}>
                          <MoreHorizontal />
                        </DropdownMenuTrigger>
                        <DropdownMenuContent align="end" className="w-44">
                          <DropdownMenuItem onClick={() => lock.mutate(a)}>
                            {lock.isPending && lock.variables === a ? <Loader2 className="animate-spin" /> : a.locked ? <LockOpen /> : <Lock />}
                            {a.locked ? "Unlock account" : "Lock account"}
                          </DropdownMenuItem>
                          <DropdownMenuSeparator />
                          <DropdownMenuItem variant="destructive" onClick={() => setToDelete(a)}>
                            <Trash2 /> Delete
                          </DropdownMenuItem>
                        </DropdownMenuContent>
                      </DropdownMenu>
                    </div>
                  )}
                </li>
              ))}
            </ul>
          )}
        </section>
      )}

      {editor && (
        <UserEditor key={editor.account ? key(editor.account) : "new"} open account={editor.account} onClose={() => setEditor(null)} onCreated={setCreds} />
      )}
      <CredentialsDialog creds={creds} onClose={() => setCreds(null)} />

      <Dialog open={!!toDelete} onOpenChange={(o) => !o && setToDelete(null)}>
        <DialogContent>
          <DialogHeader>
            <DialogTitle>Delete {toDelete && key(toDelete)}?</DialogTitle>
            <DialogDescription>Applications using this account will no longer be able to connect. Existing sessions stay open until they disconnect.</DialogDescription>
          </DialogHeader>
          <DialogFooter>
            <Button variant="outline" onClick={() => setToDelete(null)}>
              Cancel
            </Button>
            <Button variant="destructive" disabled={del.isPending} onClick={() => toDelete && del.mutate(toDelete)}>
              {del.isPending && <Loader2 className="animate-spin" />} Delete user
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>
    </>
  );
}
