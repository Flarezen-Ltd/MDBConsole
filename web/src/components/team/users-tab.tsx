"use client";

import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { toast } from "sonner";
import { Copy, KeyRound, Loader2, LogOut, MoreHorizontal, Pencil, Plus, ShieldOff, Trash2, UserCheck, UserX } from "lucide-react";
import { api, ApiError } from "@/lib/api";
import { formatTime, timeAgo } from "@/lib/format";
import { useMe } from "@/hooks/use-me";
import { PanelCard } from "@/components/panel/panel-card";
import { UserAvatar } from "@/components/panel/user-avatar";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { useConfirm } from "@/components/ui/confirm";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { NativeSelect } from "@/components/ui/native-select";
import { Skeleton } from "@/components/ui/skeleton";
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog";
import { DropdownMenu, DropdownMenuContent, DropdownMenuItem, DropdownMenuSeparator, DropdownMenuTrigger } from "@/components/ui/dropdown-menu";
import type { Person, RolesResponse } from "./types";

const err = (e: unknown, f: string) => (e instanceof ApiError ? e.message : f);

/** A generated password is shown exactly once. */
function PasswordReveal({ title, username, password, onClose }: { title: string; username: string; password: string; onClose: () => void }) {
  return (
    <Dialog open onOpenChange={(o) => !o && onClose()}>
      <DialogContent className="sm:max-w-md">
        <DialogHeader>
          <DialogTitle>{title}</DialogTitle>
          <DialogDescription>
            Give this temporary password to <strong>{username}</strong> through a safe channel. It is shown only now, and they must choose their own at first sign-in.
          </DialogDescription>
        </DialogHeader>
        <code className="block rounded-md border bg-muted/40 px-3 py-2 font-mono text-sm break-all select-all">{password}</code>
        <DialogFooter>
          <Button variant="outline" onClick={() => navigator.clipboard.writeText(password).then(() => toast.success("Copied"))}>
            <Copy /> Copy
          </Button>
          <Button onClick={onClose}>Done</Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}

function CreateDialog({ roles, onClose, onCreated }: { roles: RolesResponse["roles"]; onClose: () => void; onCreated: (u: string, pw: string | null) => void }) {
  const [fullName, setFullName] = useState("");
  const [email, setEmail] = useState("");
  const [roleId, setRoleId] = useState(String(roles.find((r) => r.name === "Read-only")?.id ?? roles[0]?.id ?? ""));
  const [password, setPassword] = useState("");
  const create = useMutation({
    mutationFn: () => api.post<{ email: string; password: string | null }>("/team/users", { email, full_name: fullName, role_id: Number(roleId), password }),
    onSuccess: (r) => onCreated(r.email, r.password),
    onError: (e) => toast.error(err(e, "Could not create the account")),
  });
  const role = roles.find((r) => String(r.id) === roleId);
  return (
    <Dialog open onOpenChange={(o) => !o && onClose()}>
      <DialogContent className="sm:max-w-lg">
        <DialogHeader>
          <DialogTitle>Add a person</DialogTitle>
          <DialogDescription>They sign in with their email and a temporary password, then choose their own.</DialogDescription>
        </DialogHeader>
        <form
          className="space-y-4"
          onSubmit={(e) => {
            e.preventDefault();
            create.mutate();
          }}
        >
          <div className="grid gap-3 sm:grid-cols-2">
            <div className="space-y-1.5">
              <Label htmlFor="nu-email">Email (they sign in with it)</Label>
              <Input id="nu-email" type="email" value={email} onChange={(e) => setEmail(e.target.value)} placeholder="alice@example.com" required autoComplete="off" />
            </div>
            <div className="space-y-1.5">
              <Label htmlFor="nu-name">Full name</Label>
              <Input id="nu-name" value={fullName} onChange={(e) => setFullName(e.target.value)} placeholder="Alice Rahman" />
            </div>
          </div>
          <div className="grid gap-3 sm:grid-cols-2">
            <div className="space-y-1.5">
              <Label htmlFor="nu-role">Role</Label>
              <NativeSelect id="nu-role" value={roleId} onChange={(e) => setRoleId(e.target.value)}>
                {roles.map((r) => (
                  <option key={r.id} value={r.id}>
                    {r.name}
                  </option>
                ))}
              </NativeSelect>
            </div>
          </div>
          {role && <p className="rounded-md bg-muted/40 px-3 py-2 text-xs text-muted-foreground">{role.description || "Custom role."}</p>}
          <div className="space-y-1.5">
            <Label htmlFor="nu-pass">
              Temporary password <span className="text-muted-foreground">(leave empty to generate one)</span>
            </Label>
            <Input id="nu-pass" type="text" value={password} onChange={(e) => setPassword(e.target.value)} minLength={password ? 10 : undefined} autoComplete="off" />
          </div>
          <DialogFooter>
            <Button type="submit" disabled={create.isPending}>
              {create.isPending && <Loader2 className="animate-spin" />} Add person
            </Button>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  );
}

function EditDialog({ person, roles, isSelf, onClose, onSaved }: { person: Person; roles: RolesResponse["roles"]; isSelf: boolean; onClose: () => void; onSaved: () => void }) {
  const [fullName, setFullName] = useState(person.full_name);
  const [email, setEmail] = useState(person.email);
  const [roleId, setRoleId] = useState(String(person.role_id));
  const save = useMutation({
    mutationFn: () => api.post(`/team/users/${person.id}`, { full_name: fullName, email, ...(Number(roleId) !== person.role_id ? { role_id: Number(roleId) } : {}) }),
    onSuccess: () => {
      toast.success("Saved");
      onSaved();
    },
    onError: (e) => toast.error(err(e, "Could not save")),
  });
  return (
    <Dialog open onOpenChange={(o) => !o && onClose()}>
      <DialogContent className="sm:max-w-md">
        <DialogHeader>
          <DialogTitle>Edit {person.email || person.username}</DialogTitle>
          <DialogDescription>Changing the role signs them out so the new access applies right away.</DialogDescription>
        </DialogHeader>
        <form
          className="space-y-4"
          onSubmit={(e) => {
            e.preventDefault();
            save.mutate();
          }}
        >
          <div className="space-y-1.5">
            <Label htmlFor="eu-name">Full name</Label>
            <Input id="eu-name" value={fullName} onChange={(e) => setFullName(e.target.value)} />
          </div>
          <div className="space-y-1.5">
            <Label htmlFor="eu-email">Email (used to sign in)</Label>
            <Input id="eu-email" type="email" value={email} onChange={(e) => setEmail(e.target.value)} required />
          </div>
          <div className="space-y-1.5">
            <Label htmlFor="eu-role">Role {isSelf && <span className="text-muted-foreground">(you can&apos;t change your own)</span>}</Label>
            <NativeSelect id="eu-role" value={roleId} onChange={(e) => setRoleId(e.target.value)} disabled={isSelf}>
              {roles.map((r) => (
                <option key={r.id} value={r.id}>
                  {r.name}
                </option>
              ))}
            </NativeSelect>
          </div>
          <DialogFooter>
            <Button type="submit" disabled={save.isPending}>
              {save.isPending && <Loader2 className="animate-spin" />} Save
            </Button>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  );
}

export function UsersTab() {
  const ask = useConfirm();
  const qc = useQueryClient();
  const { me } = useMe();
  const { data: people } = useQuery({ queryKey: ["team-users"], queryFn: () => api.get<Person[]>("/team/users") });
  const { data: rolesData } = useQuery({ queryKey: ["team-roles"], queryFn: () => api.get<RolesResponse>("/team/roles") });
  const [creating, setCreating] = useState(false);
  const [editing, setEditing] = useState<Person | null>(null);
  const [reveal, setReveal] = useState<{ title: string; username: string; password: string } | null>(null);
  const refresh = () => qc.invalidateQueries({ queryKey: ["team-users"] });
  const fail = (e: unknown) => toast.error(err(e, "Failed"));

  const resetPw = useMutation({
    mutationFn: (p: Person) => api.post<{ password: string | null }>(`/team/users/${p.id}/password`, {}),
    onSuccess: (r, p) => {
      refresh();
      if (r.password) setReveal({ title: "New temporary password", username: p.email || p.username, password: r.password });
    },
    onError: fail,
  });
  const useSimple = (path: (p: Person) => string, msg: string, method: "post" | "del" = "post", body?: unknown) =>
    useMutation({
      mutationFn: (p: Person) => (method === "post" ? api.post(path(p), body ?? {}) : api.del(path(p))),
      onSuccess: () => {
        toast.success(msg);
        refresh();
      },
      onError: fail,
    });
  const reset2fa = useSimple((p) => `/team/users/${p.id}/reset-2fa`, "Two-factor authentication reset");
  const revoke = useSimple((p) => `/team/users/${p.id}/revoke-sessions`, "Signed out everywhere");
  const del = useSimple((p) => `/team/users/${p.id}`, "Account deleted", "del");
  const setDisabled = useMutation({
    mutationFn: (v: { p: Person; disabled: boolean }) => api.post(`/team/users/${v.p.id}`, { disabled: v.disabled }),
    onSuccess: (_, v) => {
      toast.success(v.disabled ? "Account disabled" : "Account enabled");
      refresh();
    },
    onError: fail,
  });

  if (!people || !rolesData) return <Skeleton className="h-48" />;
  return (
    <PanelCard
      title="People"
      description="Everyone who can sign in to this console."
      action={
        <Button size="sm" onClick={() => setCreating(true)}>
          <Plus /> Add person
        </Button>
      }
      bodyClassName="p-0"
    >
      <ul className="divide-y">
        {people.map((p) => {
          const self = p.id === me?.id;
          return (
            <li key={p.id} className="flex flex-wrap items-center gap-x-4 gap-y-2 px-4 py-3">
              <UserAvatar id={p.id} version={p.avatar_version} name={p.full_name || p.email || p.username} className="size-9 text-sm" />
              <div className="min-w-0 flex-1">
                <p className="flex flex-wrap items-center gap-2 text-[13px] font-medium">
                  {p.full_name || p.email || p.username}
                  {self && <Badge variant="secondary">You</Badge>}
                  {p.disabled && <Badge variant="destructive">Disabled</Badge>}
                  {!p.disabled && p.must_change_password && <Badge variant="secondary">Must set password</Badge>}
                </p>
                <p className="truncate text-xs text-muted-foreground">
                  {p.email || `${p.email || p.username} (no email yet)`}
                </p>
              </div>
              <div className="flex flex-wrap items-center gap-2 text-xs">
                <Badge>{p.role}</Badge>
                <Badge variant={p.totp_enabled ? "secondary" : "outline"}>{p.totp_enabled ? "2FA on" : "2FA off"}</Badge>
                <span className="w-28 text-muted-foreground" title={p.last_login_at ? formatTime(p.last_login_at) : undefined}>
                  {p.last_login_at ? `Seen ${timeAgo(p.last_login_at)}` : "Never signed in"}
                </span>
              </div>
              <DropdownMenu>
                <DropdownMenuTrigger render={<Button size="icon-sm" variant="ghost" aria-label={`Actions for ${p.email || p.username}`}><MoreHorizontal /></Button>} />
                <DropdownMenuContent align="end" className="w-56">
                  <DropdownMenuItem onClick={() => setEditing(p)}>
                    <Pencil /> Edit
                  </DropdownMenuItem>
                  {!self && (
                    <DropdownMenuItem onClick={() => ask({ title: "Reset password?", description: `Set a new temporary password for ${p.email || p.username}. They are signed out and must choose their own.`, confirmLabel: "Reset password" }).then((ok) => ok && resetPw.mutate(p))}>
                      <KeyRound /> Reset password
                    </DropdownMenuItem>
                  )}
                  {p.totp_enabled && (
                    <DropdownMenuItem onClick={() => ask({ title: "Reset two-factor authentication?", description: `Two-factor authentication is turned off for ${p.email || p.username}. They can set it up again after signing in.`, confirmLabel: "Reset 2FA" }).then((ok) => ok && reset2fa.mutate(p))}>
                      <ShieldOff /> Reset 2FA
                    </DropdownMenuItem>
                  )}
                  {p.active_sessions > 0 && (
                    <DropdownMenuItem onClick={() => revoke.mutate(p)}>
                      <LogOut /> Sign out everywhere ({p.active_sessions})
                    </DropdownMenuItem>
                  )}
                  {!self && (
                    <>
                      <DropdownMenuSeparator />
                      <DropdownMenuItem onClick={() => setDisabled.mutate({ p, disabled: !p.disabled })}>
                        {p.disabled ? <UserCheck /> : <UserX />} {p.disabled ? "Enable account" : "Disable account"}
                      </DropdownMenuItem>
                      <DropdownMenuItem variant="destructive" onClick={() => ask({ title: `Delete ${p.email || p.username}?`, description: "This cannot be undone.", confirmLabel: "Delete", destructive: true }).then((ok) => ok && del.mutate(p))}>
                        <Trash2 /> Delete
                      </DropdownMenuItem>
                    </>
                  )}
                </DropdownMenuContent>
              </DropdownMenu>
            </li>
          );
        })}
      </ul>
      {creating && (
        <CreateDialog
          roles={rolesData.roles}
          onClose={() => setCreating(false)}
          onCreated={(u, pw) => {
            setCreating(false);
            refresh();
            qc.invalidateQueries({ queryKey: ["team-roles"] });
            if (pw) setReveal({ title: "Account created", username: u, password: pw });
            else toast.success("Account created");
          }}
        />
      )}
      {editing && (
        <EditDialog
          key={editing.id}
          person={editing}
          roles={rolesData.roles}
          isSelf={editing.id === me?.id}
          onClose={() => setEditing(null)}
          onSaved={() => {
            setEditing(null);
            refresh();
            qc.invalidateQueries({ queryKey: ["team-roles"] });
          }}
        />
      )}
      {reveal && <PasswordReveal {...reveal} onClose={() => setReveal(null)} />}
    </PanelCard>
  );
}
