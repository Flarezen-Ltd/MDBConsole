"use client";

import { useState } from "react";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { toast } from "sonner";
import { Check, Copy, Loader2, Plus } from "lucide-react";
import { api, ApiError } from "@/lib/api";
import { generatePassword } from "@/lib/password";
import { defaultCollation, useCharsets } from "@/hooks/use-charsets";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { NativeSelect } from "@/components/ui/native-select";
import { Switch } from "@/components/ui/switch";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";

export function CharsetFields({
  charset,
  collation,
  onChange,
}: {
  charset: string;
  collation: string;
  onChange: (charset: string, collation: string) => void;
}) {
  const { data: cs } = useCharsets();
  const collations = cs?.collations.filter((c) => c.charset === charset) ?? [];
  return (
    <div className="grid gap-3 sm:grid-cols-2">
      <div className="space-y-1.5">
        <Label className="text-[13px]">Character set</Label>
        <NativeSelect value={charset} onChange={(e) => onChange(e.target.value, defaultCollation(cs, e.target.value))}>
          {cs?.charsets.map((c) => (
            <option key={c} value={c}>
              {c}
              {c === "utf8mb4" ? " (recommended)" : ""}
            </option>
          ))}
        </NativeSelect>
      </div>
      <div className="space-y-1.5">
        <Label className="text-[13px]">Collation</Label>
        <NativeSelect value={collation} onChange={(e) => onChange(charset, e.target.value)}>
          {collations.map((c) => (
            <option key={c.name} value={c.name}>
              {c.name}
              {c.is_default ? " (default)" : ""}
            </option>
          ))}
        </NativeSelect>
      </div>
    </div>
  );
}

export interface Credentials {
  database?: string;
  user: string;
  host: string;
  password: string;
}

export function CredentialsDialog({ creds, onClose }: { creds: Credentials | null; onClose: () => void }) {
  const [copied, setCopied] = useState<string | null>(null);
  const copy = (label: string, value: string) =>
    navigator.clipboard.writeText(value).then(() => {
      setCopied(label);
      setTimeout(() => setCopied(null), 1500);
    });
  if (!creds) return null;
  const rows: [string, string][] = [
    ...(creds.database ? ([["Database", creds.database]] as [string, string][]) : []),
    ["Username", creds.user],
    ["Host", creds.host],
    ["Password", creds.password],
  ];
  const all = rows.map(([k, v]) => `${k}: ${v}`).join("\n");
  return (
    <Dialog open onOpenChange={(o) => !o && onClose()}>
      <DialogContent>
        <DialogHeader>
          <DialogTitle>Save these credentials</DialogTitle>
          <DialogDescription>The password is shown only once. Store it in your password manager or app config now.</DialogDescription>
        </DialogHeader>
        <dl className="divide-y rounded-md border">
          {rows.map(([k, v]) => (
            <div key={k} className="flex items-center gap-3 px-3 py-2">
              <dt className="w-20 shrink-0 text-xs text-muted-foreground">{k}</dt>
              <dd className="min-w-0 flex-1 truncate font-mono text-[13px]">{v}</dd>
              <Button variant="ghost" size="icon-xs" aria-label={`Copy ${k}`} onClick={() => copy(k, v)}>
                {copied === k ? <Check /> : <Copy />}
              </Button>
            </div>
          ))}
        </dl>
        <DialogFooter>
          <Button variant="outline" onClick={() => copy("all", all)}>
            {copied === "all" ? <Check /> : <Copy />} Copy all
          </Button>
          <Button onClick={onClose}>Done</Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}

export function CreateDatabase() {
  const qc = useQueryClient();
  const { data: cs } = useCharsets();
  const [open, setOpen] = useState(false);
  const [name, setName] = useState("");
  const [charset, setCharset] = useState("utf8mb4");
  const [collation, setCollation] = useState("");
  const [withUser, setWithUser] = useState(true);
  const [creds, setCreds] = useState<Credentials | null>(null);
  const effectiveCollation = collation || defaultCollation(cs, charset);
  const validName = /^[A-Za-z0-9_$-]{1,64}$/.test(name);

  const create = useMutation({
    mutationFn: async () => {
      await api.post("/databases", { name, charset, collation: effectiveCollation });
      if (!withUser) return null;
      const user = name.replace(/[^A-Za-z0-9_.-]/g, "_").slice(0, 32);
      const password = generatePassword();
      try {
        await api.post("/users", {
          user,
          hosts: ["localhost"],
          password,
          grants: [{ database: name, privileges: ["ALL"], grant_option: false }],
        });
      } catch (e) {
        throw new Error(`Database created, but the user could not be: ${e instanceof Error ? e.message : e}`);
      }
      return { database: name, user, host: "localhost", password };
    },
    onSuccess: (c) => {
      toast.success(`Database ${name} created`);
      qc.invalidateQueries({ queryKey: ["databases"] });
      qc.invalidateQueries({ queryKey: ["users"] });
      setOpen(false);
      setName("");
      if (c) setCreds(c);
    },
    onError: (e) => {
      toast.error(e instanceof ApiError || e instanceof Error ? e.message : "Create failed");
      qc.invalidateQueries({ queryKey: ["databases"] });
    },
  });

  return (
    <>
      <Button onClick={() => setOpen(true)}>
        <Plus /> New database
      </Button>
      <Dialog open={open} onOpenChange={setOpen}>
        <DialogContent>
          <DialogHeader>
            <DialogTitle>Create database</DialogTitle>
            <DialogDescription>utf8mb4 supports every Unicode character, including emoji.</DialogDescription>
          </DialogHeader>
          <form
            className="space-y-4"
            onSubmit={(e) => {
              e.preventDefault();
              if (validName) create.mutate();
            }}
          >
            <div className="space-y-1.5">
              <Label htmlFor="dbname" className="text-[13px]">
                Name
              </Label>
              <Input id="dbname" value={name} onChange={(e) => setName(e.target.value)} placeholder="e.g. shop_production" autoFocus className="font-mono" />
              {name && !validName && <p className="text-xs text-destructive">Use 1–64 letters, digits, _, $ or -.</p>}
            </div>
            <CharsetFields
              charset={charset}
              collation={effectiveCollation}
              onChange={(c, col) => {
                setCharset(c);
                setCollation(col);
              }}
            />
            <label className="flex items-start justify-between gap-4 rounded-md border p-3">
              <span>
                <span className="block text-[13px] font-medium">Create a user for this database</span>
                <span className="block text-xs text-muted-foreground">
                  User <code className="font-mono">{name || "…"}</code>@localhost with full access to it and a generated password.
                </span>
              </span>
              <Switch checked={withUser} onCheckedChange={setWithUser} />
            </label>
            <DialogFooter>
              <Button type="button" variant="outline" onClick={() => setOpen(false)}>
                Cancel
              </Button>
              <Button type="submit" disabled={!validName || create.isPending}>
                {create.isPending && <Loader2 className="animate-spin" />} Create database
              </Button>
            </DialogFooter>
          </form>
        </DialogContent>
      </Dialog>
      <CredentialsDialog creds={creds} onClose={() => setCreds(null)} />
    </>
  );
}
