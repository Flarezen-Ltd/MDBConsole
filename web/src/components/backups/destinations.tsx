"use client";

import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { toast } from "sonner";
import { CheckCircle2, Cloud, Loader2, Pencil, Plus, Trash2, Zap } from "lucide-react";
import { api, ApiError } from "@/lib/api";
import type { Destination } from "@/lib/types";
import { cn } from "@/lib/utils";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { Switch } from "@/components/ui/switch";
import { Skeleton } from "@/components/ui/skeleton";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";

const PROVIDERS = [
  { id: "aws", label: "Amazon S3", endpoint: "https://s3.{region}.amazonaws.com", region: "us-east-1", pathStyle: false },
  { id: "r2", label: "Cloudflare R2", endpoint: "https://<account-id>.r2.cloudflarestorage.com", region: "auto", pathStyle: true },
  { id: "wasabi", label: "Wasabi", endpoint: "https://s3.{region}.wasabisys.com", region: "us-east-1", pathStyle: true },
  { id: "b2", label: "Backblaze B2", endpoint: "https://s3.{region}.backblazeb2.com", region: "us-west-004", pathStyle: true },
  { id: "do", label: "DigitalOcean Spaces", endpoint: "https://{region}.digitaloceanspaces.com", region: "nyc3", pathStyle: false },
  { id: "minio", label: "MinIO / other", endpoint: "https://minio.example.com", region: "us-east-1", pathStyle: true },
];

export function providerLabel(endpoint: string) {
  const e = endpoint.toLowerCase();
  if (e.includes("amazonaws.com")) return "Amazon S3";
  if (e.includes("r2.cloudflarestorage")) return "Cloudflare R2";
  if (e.includes("wasabisys")) return "Wasabi";
  if (e.includes("backblazeb2")) return "Backblaze B2";
  if (e.includes("digitaloceanspaces")) return "DigitalOcean Spaces";
  return "S3-compatible";
}

interface Form {
  name: string;
  endpoint: string;
  region: string;
  bucket: string;
  prefix: string;
  access_key: string;
  secret_key: string;
  path_style: boolean;
}

const EMPTY: Form = { name: "", endpoint: "", region: "us-east-1", bucket: "", prefix: "", access_key: "", secret_key: "", path_style: true };

function DestinationDialog({ initial, onClose }: { initial: Destination | null; onClose: () => void }) {
  const qc = useQueryClient();
  const [provider, setProvider] = useState(initial ? "" : "aws");
  const [form, setForm] = useState<Form>(initial ? { ...initial, secret_key: "" } : { ...EMPTY, endpoint: "https://s3.us-east-1.amazonaws.com", path_style: false });
  const [tested, setTested] = useState<number | null>(null);
  const set = (p: Partial<Form>) => {
    setForm((f) => ({ ...f, ...p }));
    setTested(null);
  };

  const pick = (id: string) => {
    const p = PROVIDERS.find((x) => x.id === id)!;
    setProvider(id);
    set({ endpoint: p.endpoint.replace("{region}", p.region), region: p.region, path_style: p.pathStyle });
  };

  const test = useMutation({
    mutationFn: () => api.post<{ ms: number }>("/backups/destinations/test", { ...form, id: initial?.id }),
    onSuccess: (r) => {
      setTested(r.ms);
      toast.success(`Connection OK (${r.ms} ms) — write, read, delete and list all work`);
    },
    onError: (e) => toast.error(e instanceof ApiError ? e.message : "Connection failed"),
  });
  const save = useMutation({
    mutationFn: () => (initial ? api.post(`/backups/destinations/${initial.id}`, form) : api.post("/backups/destinations", form)),
    onSuccess: () => {
      toast.success(initial ? "Destination updated" : "Destination added");
      qc.invalidateQueries({ queryKey: ["backup-destinations"] });
      onClose();
    },
    onError: (e) => toast.error(e instanceof ApiError ? e.message : "Save failed"),
  });
  const valid = form.name && form.endpoint && form.bucket && form.access_key && (initial || form.secret_key);

  return (
    <Dialog open onOpenChange={(o) => !o && onClose()}>
      <DialogContent className="sm:max-w-2xl">
        <DialogHeader>
          <DialogTitle>{initial ? `Edit ${initial.name}` : "Add S3 destination"}</DialogTitle>
          <DialogDescription>Any S3-compatible storage. Credentials are encrypted on this server.</DialogDescription>
        </DialogHeader>
        {!initial && (
          <div className="flex flex-wrap gap-1.5">
            {PROVIDERS.map((p) => (
              <button
                key={p.id}
                type="button"
                onClick={() => pick(p.id)}
                className={cn("rounded-md border px-2.5 py-1 text-xs", provider === p.id ? "border-primary bg-primary/10 text-primary" : "text-muted-foreground hover:text-foreground")}
              >
                {p.label}
              </button>
            ))}
          </div>
        )}
        <form
          id="dest-form"
          className="grid gap-3 sm:grid-cols-2"
          onSubmit={(e) => {
            e.preventDefault();
            if (valid) save.mutate();
          }}
        >
          <div className="space-y-1.5">
            <Label className="text-[13px]">Name</Label>
            <Input value={form.name} onChange={(e) => set({ name: e.target.value })} placeholder="Primary offsite" />
          </div>
          <div className="space-y-1.5">
            <Label className="text-[13px]">Region</Label>
            <Input value={form.region} onChange={(e) => set({ region: e.target.value })} className="font-mono" />
          </div>
          <div className="space-y-1.5 sm:col-span-2">
            <Label className="text-[13px]">Endpoint</Label>
            <Input value={form.endpoint} onChange={(e) => set({ endpoint: e.target.value })} className="font-mono" />
          </div>
          <div className="space-y-1.5">
            <Label className="text-[13px]">Bucket</Label>
            <Input value={form.bucket} onChange={(e) => set({ bucket: e.target.value })} className="font-mono" placeholder="my-db-backups" />
          </div>
          <div className="space-y-1.5">
            <Label className="text-[13px]">Path prefix (optional)</Label>
            <Input value={form.prefix} onChange={(e) => set({ prefix: e.target.value })} className="font-mono" placeholder="servers/prod" />
          </div>
          <div className="space-y-1.5">
            <Label className="text-[13px]">Access key ID</Label>
            <Input value={form.access_key} onChange={(e) => set({ access_key: e.target.value })} className="font-mono" autoComplete="off" />
          </div>
          <div className="space-y-1.5">
            <Label className="text-[13px]">Secret access key</Label>
            <Input
              type="password"
              value={form.secret_key}
              onChange={(e) => set({ secret_key: e.target.value })}
              className="font-mono"
              autoComplete="new-password"
              placeholder={initial ? "Leave empty to keep the stored key" : ""}
            />
          </div>
          <label className="flex items-center justify-between gap-3 rounded-md border p-2.5 sm:col-span-2">
            <span>
              <span className="block text-[13px] font-medium">Path-style addressing</span>
              <span className="block text-xs text-muted-foreground">endpoint/bucket/key — needed by MinIO, R2, B2 and most non-AWS providers.</span>
            </span>
            <Switch checked={form.path_style} onCheckedChange={(v) => set({ path_style: v })} />
          </label>
        </form>
        <p className="text-xs text-muted-foreground">
          Tip: create a key limited to this bucket with read, write, list and delete permission. Turn on versioning or object lock on the bucket for
          ransomware protection.
        </p>
        <DialogFooter className="items-center sm:justify-between">
          <Button variant="outline" disabled={!valid || test.isPending} onClick={() => test.mutate()}>
            {test.isPending ? <Loader2 className="animate-spin" /> : tested != null ? <CheckCircle2 className="text-primary" /> : <Zap />} Test connection
          </Button>
          <div className="flex gap-2">
            <Button variant="outline" onClick={onClose}>
              Cancel
            </Button>
            <Button type="submit" form="dest-form" disabled={!valid || save.isPending}>
              {save.isPending && <Loader2 className="animate-spin" />} {initial ? "Save" : "Add destination"}
            </Button>
          </div>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}

export function useDestinations() {
  return useQuery({ queryKey: ["backup-destinations"], queryFn: () => api.get<Destination[]>("/backups/destinations") });
}

export function Destinations() {
  const qc = useQueryClient();
  const { data, isLoading } = useDestinations();
  const [editing, setEditing] = useState<{ d: Destination | null } | null>(null);
  const [toDelete, setToDelete] = useState<Destination | null>(null);
  const del = useMutation({
    mutationFn: (d: Destination) => api.del(`/backups/destinations/${d.id}`),
    onSuccess: () => {
      toast.success("Destination removed (objects in the bucket were not touched)");
      setToDelete(null);
      qc.invalidateQueries({ queryKey: ["backup-destinations"] });
      qc.invalidateQueries({ queryKey: ["backup-schedules"] });
    },
    onError: (e) => toast.error(e instanceof ApiError ? e.message : "Failed"),
  });

  return (
    <div className="space-y-3">
      <div className="flex justify-end">
        <Button onClick={() => setEditing({ d: null })}>
          <Plus /> Add destination
        </Button>
      </div>
      {isLoading ? (
        <Skeleton className="h-28 rounded-lg" />
      ) : !data?.length ? (
        <div className="flex flex-col items-center gap-2 rounded-lg border border-dashed bg-card px-4 py-12 text-center">
          <Cloud className="size-7 text-muted-foreground" />
          <p className="text-sm font-medium">No storage yet</p>
          <p className="text-[13px] text-muted-foreground">Add an S3-compatible bucket to store encrypted backups off this server.</p>
        </div>
      ) : (
        <div className="grid gap-3 md:grid-cols-2 xl:grid-cols-3">
          {data.map((d) => (
            <section key={d.id} className="rounded-lg border bg-card p-4">
              <div className="flex items-start gap-3">
                <span className="grid size-9 shrink-0 place-items-center rounded-md bg-sky-500/10 text-sky-600 dark:text-sky-400">
                  <Cloud className="size-4.5" />
                </span>
                <div className="min-w-0 flex-1">
                  <p className="truncate text-sm font-medium">{d.name}</p>
                  <p className="text-xs text-muted-foreground">{providerLabel(d.endpoint)}</p>
                </div>
                <Button variant="ghost" size="icon-xs" aria-label="Edit" onClick={() => setEditing({ d })}>
                  <Pencil />
                </Button>
                <Button variant="ghost" size="icon-xs" aria-label="Remove" onClick={() => setToDelete(d)}>
                  <Trash2 />
                </Button>
              </div>
              <dl className="mt-3 space-y-1 text-xs">
                <div className="flex justify-between gap-3">
                  <dt className="text-muted-foreground">Bucket</dt>
                  <dd className="truncate font-mono">{d.bucket}/{d.prefix}</dd>
                </div>
                <div className="flex justify-between gap-3">
                  <dt className="text-muted-foreground">Endpoint</dt>
                  <dd className="truncate font-mono">{d.endpoint.replace(/^https?:\/\//, "")}</dd>
                </div>
              </dl>
            </section>
          ))}
        </div>
      )}
      {editing && <DestinationDialog initial={editing.d} onClose={() => setEditing(null)} />}
      <Dialog open={!!toDelete} onOpenChange={(o) => !o && setToDelete(null)}>
        <DialogContent>
          <DialogHeader>
            <DialogTitle>Remove {toDelete?.name}?</DialogTitle>
            <DialogDescription>Schedules using it are removed too. Backups already in the bucket are kept and can still be restored.</DialogDescription>
          </DialogHeader>
          <DialogFooter>
            <Button variant="outline" onClick={() => setToDelete(null)}>
              Cancel
            </Button>
            <Button variant="destructive" disabled={del.isPending} onClick={() => toDelete && del.mutate(toDelete)}>
              Remove
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>
    </div>
  );
}
