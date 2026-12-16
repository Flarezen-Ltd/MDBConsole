"use client";

import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { toast } from "sonner";
import { Loader2, Lock, Pencil, Plus, ShieldCheck, Trash2 } from "lucide-react";
import { api, ApiError } from "@/lib/api";
import { PanelCard } from "@/components/panel/panel-card";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { useConfirm } from "@/components/ui/confirm";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { Skeleton } from "@/components/ui/skeleton";
import { Switch } from "@/components/ui/switch";
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog";
import type { PermDef, Role, RolesResponse } from "./types";

const err = (e: unknown, f: string) => (e instanceof ApiError ? e.message : f);

function RoleDialog({ role, catalogue, onClose, onSaved }: { role: Role | null; catalogue: PermDef[]; onClose: () => void; onSaved: () => void }) {
  const readOnly = !!role?.builtin;
  const all = role?.permissions.includes("*") ?? false;
  const [name, setName] = useState(role?.name ?? "");
  const [description, setDescription] = useState(role?.description ?? "");
  const [require2fa, setRequire2fa] = useState(role?.require_2fa ?? false);
  const [perms, setPerms] = useState<string[]>(role?.permissions ?? []);

  const save = useMutation({
    mutationFn: () => {
      const body = { name, description, permissions: perms, require_2fa: require2fa };
      return role ? api.post(`/team/roles/${role.id}`, body) : api.post("/team/roles", body);
    },
    onSuccess: () => {
      toast.success("Role saved");
      onSaved();
    },
    onError: (e) => toast.error(err(e, "Could not save the role")),
  });

  const groups = [...new Set(catalogue.map((p) => p.group))];
  const has = (id: string) => all || perms.includes(id);
  const toggle = (id: string) => setPerms((cur) => (cur.includes(id) ? cur.filter((p) => p !== id) : [...cur, id]));
  const toggleGroup = (g: string, on: boolean) => {
    const ids = catalogue.filter((p) => p.group === g).map((p) => p.id);
    setPerms((cur) => (on ? [...new Set([...cur, ...ids])] : cur.filter((p) => !ids.includes(p))));
  };

  return (
    <Dialog open onOpenChange={(o) => !o && onClose()}>
      <DialogContent className="max-h-[90vh] overflow-y-auto sm:max-w-2xl">
        <DialogHeader>
          <DialogTitle>{role ? (readOnly ? role.name : `Edit ${role.name}`) : "New role"}</DialogTitle>
          <DialogDescription>
            {readOnly ? "Built-in roles keep their permissions. You can still require two-factor authentication for everyone who holds one." : "Pick exactly what people with this role may do."}
          </DialogDescription>
        </DialogHeader>
        <form
          className="space-y-4"
          onSubmit={(e) => {
            e.preventDefault();
            save.mutate();
          }}
        >
          {!readOnly && (
            <div className="grid gap-3 sm:grid-cols-2">
              <div className="space-y-1.5">
                <Label htmlFor="rl-name">Name</Label>
                <Input id="rl-name" value={name} onChange={(e) => setName(e.target.value)} placeholder="Deployer" required />
              </div>
              <div className="space-y-1.5">
                <Label htmlFor="rl-desc">Description</Label>
                <Input id="rl-desc" value={description} onChange={(e) => setDescription(e.target.value)} placeholder="What this role is for" />
              </div>
            </div>
          )}
          {readOnly && <p className="text-[13px] text-muted-foreground">{role?.description}</p>}

          <label className="flex items-start gap-3 rounded-md border bg-muted/30 p-3 text-[13px]">
            <Switch checked={require2fa} onCheckedChange={setRequire2fa} />
            <span>
              <span className="font-medium">Require two-factor authentication</span>
              <span className="block text-xs text-muted-foreground">People with this role must set up 2FA before they can use anything else.</span>
            </span>
          </label>

          <div className="space-y-3">
            {all && <p className="rounded-md bg-primary/5 px-3 py-2 text-[13px]">This role can do everything, including managing the team.</p>}
            {groups.map((g) => {
              const items = catalogue.filter((p) => p.group === g);
              const everyOn = items.every((p) => has(p.id));
              return (
                <fieldset key={g} className="rounded-md border">
                  <legend className="sr-only">{g}</legend>
                  <div className="flex items-center justify-between border-b bg-muted/30 px-3 py-1.5">
                    <span className="text-xs font-medium tracking-wide text-muted-foreground uppercase">{g}</span>
                    {!readOnly && (
                      <button type="button" className="text-xs text-primary hover:underline" onClick={() => toggleGroup(g, !everyOn)}>
                        {everyOn ? "Clear" : "Select all"}
                      </button>
                    )}
                  </div>
                  <ul className="divide-y">
                    {items.map((p) => (
                      <li key={p.id}>
                        <label className="flex items-start gap-3 px-3 py-2 text-[13px]">
                          <input type="checkbox" className="mt-0.5 size-4 accent-[var(--primary)]" checked={has(p.id)} disabled={readOnly} onChange={() => toggle(p.id)} />
                          <span className="min-w-0 flex-1">
                            <span className="flex items-center gap-2 font-medium">
                              {p.label}
                              {p.sensitive && (
                                <Badge variant="secondary" className="text-[10px]">
                                  powerful
                                </Badge>
                              )}
                            </span>
                            {p.description && <span className="block text-xs text-muted-foreground">{p.description}</span>}
                          </span>
                        </label>
                      </li>
                    ))}
                  </ul>
                </fieldset>
              );
            })}
          </div>

          <DialogFooter>
            <Button type="button" variant="ghost" onClick={onClose}>
              Cancel
            </Button>
            <Button type="submit" disabled={save.isPending || (!readOnly && perms.length === 0)}>
              {save.isPending && <Loader2 className="animate-spin" />} {readOnly ? "Save" : role ? "Save role" : "Create role"}
            </Button>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  );
}

export function RolesTab() {
  const ask = useConfirm();
  const qc = useQueryClient();
  const { data } = useQuery({ queryKey: ["team-roles"], queryFn: () => api.get<RolesResponse>("/team/roles") });
  const [editing, setEditing] = useState<Role | "new" | null>(null);
  const refresh = () => {
    qc.invalidateQueries({ queryKey: ["team-roles"] });
    qc.invalidateQueries({ queryKey: ["team-users"] });
  };
  const del = useMutation({
    mutationFn: (r: Role) => api.del(`/team/roles/${r.id}`),
    onSuccess: refresh,
    onError: (e) => toast.error(err(e, "Could not delete")),
  });
  if (!data) return <Skeleton className="h-48" />;
  return (
    <PanelCard
      title="Roles"
      description="A role is a set of permissions. Built-in roles cover common jobs; create your own for anything else."
      action={
        <Button size="sm" onClick={() => setEditing("new")}>
          <Plus /> New role
        </Button>
      }
      bodyClassName="p-0"
    >
      <ul className="divide-y">
        {data.roles.map((r) => (
          <li key={r.id} className="flex flex-wrap items-start gap-3 px-4 py-3">
            <span className="mt-0.5 grid size-8 shrink-0 place-items-center rounded-md bg-primary/10 text-primary">{r.builtin ? <Lock className="size-4" /> : <ShieldCheck className="size-4" />}</span>
            <div className="min-w-0 flex-1">
              <p className="flex flex-wrap items-center gap-2 text-[13px] font-medium">
                {r.name}
                {r.builtin && <Badge variant="secondary">Built-in</Badge>}
                {r.require_2fa && <Badge>2FA required</Badge>}
              </p>
              <p className="text-xs text-muted-foreground">{r.description || "No description."}</p>
              <p className="mt-1 text-xs text-muted-foreground">
                {r.permissions.includes("*") ? "Everything" : `${r.permissions.length} permission${r.permissions.length === 1 ? "" : "s"}`} · {r.users} {r.users === 1 ? "person" : "people"}
              </p>
            </div>
            <span className="flex gap-1">
              <Button size="icon-sm" variant="ghost" aria-label={r.builtin ? `View ${r.name}` : `Edit ${r.name}`} onClick={() => setEditing(r)}>
                <Pencil />
              </Button>
              {!r.builtin && (
                <Button size="icon-sm" variant="ghost" aria-label={`Delete ${r.name}`} onClick={() => ask({ title: `Delete the role "${r.name}"?`, confirmLabel: "Delete", destructive: true }).then((ok) => ok && del.mutate(r))}>
                  <Trash2 />
                </Button>
              )}
            </span>
          </li>
        ))}
      </ul>
      {editing && (
        <RoleDialog
          key={editing === "new" ? "new" : editing.id}
          role={editing === "new" ? null : editing}
          catalogue={data.catalogue}
          onClose={() => setEditing(null)}
          onSaved={() => {
            setEditing(null);
            refresh();
          }}
        />
      )}
    </PanelCard>
  );
}
