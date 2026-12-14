"use client";

import { useState } from "react";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { toast } from "sonner";
import { Check, Copy, Download, KeyRound, Loader2, ShieldCheck, Upload } from "lucide-react";
import { api, ApiError } from "@/lib/api";
import type { KeyStatus } from "@/lib/types";
import { Button } from "@/components/ui/button";
import { Label } from "@/components/ui/label";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";

function ShowOnce({ secret, serverId, onDone }: { secret: string; serverId: string; onDone: () => void }) {
  const [copied, setCopied] = useState(false);
  const [saved, setSaved] = useState(false);
  const download = () => {
    const body = `# DB Server Manager — backup recovery key\n# Server: ${serverId}\n# Created: ${new Date().toISOString()}\n# Keep this file safe. Without it, backups cannot be restored.\n${secret}\n`;
    const url = URL.createObjectURL(new Blob([body], { type: "text/plain" }));
    const a = Object.assign(document.createElement("a"), { href: url, download: `mdbpanel-recovery-key-${serverId.slice(0, 8)}.txt` });
    a.click();
    URL.revokeObjectURL(url);
    setSaved(true);
  };
  return (
    <Dialog open onOpenChange={() => {}}>
      <DialogContent showCloseButton={false} className="sm:max-w-xl">
        <DialogHeader>
          <DialogTitle>Save your recovery key</DialogTitle>
          <DialogDescription>
            Every backup is encrypted with this key. It is shown <b>only once</b>. If you lose it, your backups can never be restored — not
            by you, not by us.
          </DialogDescription>
        </DialogHeader>
        <div className="rounded-md border bg-muted/40 p-3">
          <code className="block font-mono text-xs leading-relaxed break-all select-all">{secret}</code>
        </div>
        <div className="flex flex-wrap gap-2">
          <Button
            variant="outline"
            onClick={() =>
              navigator.clipboard.writeText(secret).then(() => {
                setCopied(true);
                setSaved(true);
              })
            }
          >
            {copied ? <Check /> : <Copy />} {copied ? "Copied" : "Copy"}
          </Button>
          <Button variant="outline" onClick={download}>
            <Download /> Download .txt
          </Button>
        </div>
        <p className="text-xs text-muted-foreground">
          Store it in a password manager or offline. It is standard <code className="font-mono">age</code> (post-quantum): backups can be
          decrypted even without this panel.
        </p>
        <label className="flex items-start gap-2 rounded-md border border-warning/40 bg-warning/10 p-3 text-[13px]">
          <input type="checkbox" checked={saved} onChange={(e) => setSaved(e.target.checked)} className="mt-0.5 accent-[var(--primary)]" />I have stored the recovery key somewhere safe, outside this server.
        </label>
        <DialogFooter>
          <Button disabled={!saved} onClick={onDone}>
            Done
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}

export function KeySetup({ status }: { status: KeyStatus }) {
  const qc = useQueryClient();
  const [secret, setSecret] = useState<string | null>(null);
  const [importOpen, setImportOpen] = useState(false);
  const [importText, setImportText] = useState("");

  const generate = useMutation({
    mutationFn: () => api.post<{ secret: string }>("/backups/key/generate"),
    onSuccess: (r) => setSecret(r.secret),
    onError: (e) => toast.error(e instanceof ApiError ? e.message : "Failed"),
  });
  const importKey = useMutation({
    mutationFn: () => api.post("/backups/key/import", { secret: importText }),
    onSuccess: () => {
      toast.success("Recovery key imported");
      setImportOpen(false);
      qc.invalidateQueries({ queryKey: ["backup-key"] });
    },
    onError: (e) => toast.error(e instanceof ApiError ? e.message : "Failed"),
  });

  if (status.configured) {
    return (
      <section className="flex flex-col gap-3 rounded-lg border bg-card p-4 sm:flex-row sm:items-center">
        <span className="grid size-10 shrink-0 place-items-center rounded-md bg-primary/10 text-primary">
          <ShieldCheck className="size-5" />
        </span>
        <div className="min-w-0 flex-1">
          <p className="text-sm font-medium">Backups are end-to-end encrypted</p>
          <p className="text-[13px] text-muted-foreground">
            Post-quantum age encryption · key ID <code className="font-mono">{status.key_id}</code> · server{" "}
            <code className="font-mono">{status.server_id.slice(0, 8)}</code>. You&apos;ll need your recovery key to restore.
          </p>
        </div>
      </section>
    );
  }

  return (
    <section className="overflow-hidden rounded-lg border bg-card">
      <div className="grid gap-5 p-5 md:grid-cols-[1fr_auto] md:items-center">
        <div className="flex gap-4">
          <span className="grid size-11 shrink-0 place-items-center rounded-md bg-warning/15 text-amber-600 dark:text-warning">
            <KeyRound className="size-5" />
          </span>
          <div>
            <h2 className="text-sm font-semibold">Set up backup encryption</h2>
            <p className="mt-1 max-w-2xl text-[13px] text-muted-foreground">
              Backups are compressed and encrypted on this server before upload, so your storage provider never sees your data. The server
              only keeps the public half; you keep the recovery key needed to restore.
            </p>
          </div>
        </div>
        <div className="flex flex-wrap gap-2 md:justify-end">
          <Button variant="outline" onClick={() => setImportOpen(true)}>
            <Upload /> Use existing key
          </Button>
          <Button disabled={generate.isPending} onClick={() => generate.mutate()}>
            {generate.isPending ? <Loader2 className="animate-spin" /> : <KeyRound />} Generate recovery key
          </Button>
        </div>
      </div>

      {secret && (
        <ShowOnce
          secret={secret}
          serverId={status.server_id}
          onDone={() => {
            setSecret(null);
            qc.invalidateQueries({ queryKey: ["backup-key"] });
          }}
        />
      )}

      <Dialog open={importOpen} onOpenChange={setImportOpen}>
        <DialogContent>
          <DialogHeader>
            <DialogTitle>Use an existing recovery key</DialogTitle>
            <DialogDescription>For example the key from a previous server, so all backups share one key.</DialogDescription>
          </DialogHeader>
          <div className="space-y-1.5">
            <Label htmlFor="imp" className="text-[13px]">
              Recovery key
            </Label>
            <textarea
              id="imp"
              value={importText}
              onChange={(e) => setImportText(e.target.value)}
              placeholder="AGE-SECRET-KEY-PQ-1…"
              rows={3}
              spellCheck={false}
              className="w-full rounded-lg border border-input bg-transparent p-2.5 font-mono text-xs outline-none focus-visible:border-ring focus-visible:ring-3 focus-visible:ring-ring/50 dark:bg-input/30"
            />
          </div>
          <DialogFooter>
            <Button variant="outline" onClick={() => setImportOpen(false)}>
              Cancel
            </Button>
            <Button disabled={!importText.trim().startsWith("AGE-SECRET-KEY-PQ-1") || importKey.isPending} onClick={() => importKey.mutate()}>
              {importKey.isPending && <Loader2 className="animate-spin" />} Import key
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>
    </section>
  );
}
