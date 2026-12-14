"use client";

import { useState } from "react";
import { Ban, Database, Globe, Loader2, Plus, Terminal, Wrench } from "lucide-react";
import type { FwAction, FwProto } from "@/lib/types";
import { cn } from "@/lib/utils";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { NativeSelect } from "@/components/ui/native-select";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { useFirewallChange } from "./hooks";

interface Form {
  action: FwAction;
  proto: FwProto;
  port: string;
  source: string;
  comment: string;
}

const TEMPLATES: { id: string; label: string; hint: string; icon: typeof Plus; form: Form; needsSource?: boolean }[] = [
  { id: "mariadb", label: "MariaDB from IP", hint: "Let an app server reach port 3306", icon: Database, form: { action: "allow", proto: "tcp", port: "3306", source: "", comment: "MariaDB client" }, needsSource: true },
  { id: "web", label: "Web server", hint: "HTTP and HTTPS from anywhere", icon: Globe, form: { action: "allow", proto: "tcp", port: "80,443", source: "", comment: "Web" } },
  { id: "ssh", label: "SSH, rate-limited", hint: "Slow down brute-force attempts", icon: Terminal, form: { action: "limit", proto: "tcp", port: "22", source: "", comment: "SSH limited" } },
  { id: "block", label: "Block an IP", hint: "Drop all traffic from an address or range", icon: Ban, form: { action: "deny", proto: "any", port: "", source: "", comment: "Blocked" }, needsSource: true },
  { id: "custom", label: "Custom rule", hint: "Any port, protocol and source", icon: Wrench, form: { action: "allow", proto: "tcp", port: "", source: "", comment: "" } },
];

const PORT_RE = /^\d{1,5}([:-]\d{1,5})?(,\d{1,5}([:-]\d{1,5})?)*$/;
const SOURCE_RE = /^[0-9a-fA-F.:]+(\/\d{1,3})?$/;

export function AddRule({ backend, initial, trigger }: { backend: "ufw" | "firewalld"; initial?: Partial<Form>; trigger?: React.ReactNode }) {
  const [open, setOpen] = useState(false);
  const [template, setTemplate] = useState("mariadb");
  const [form, setForm] = useState<Form>({ ...TEMPLATES[0].form, ...initial });
  const add = useFirewallChange<Form>("/firewall/rules", (f) => `Rule added: ${f.action} ${f.port || "all ports"} from ${f.source || "anywhere"}`);

  const tpl = TEMPLATES.find((t) => t.id === template)!;
  const portOk = form.port === "" || PORT_RE.test(form.port.replace(/\s/g, ""));
  const sourceOk = form.source === "" || SOURCE_RE.test(form.source.trim());
  const valid = portOk && sourceOk && (form.port !== "" || form.source !== "") && (!tpl.needsSource || form.source !== "");
  const multiNeedsProto = form.proto === "any" && /[,:-]/.test(form.port);

  const pick = (id: string) => {
    setTemplate(id);
    setForm({ ...TEMPLATES.find((t) => t.id === id)!.form });
  };

  return (
    <>
      <span onClick={() => setOpen(true)}>
        {trigger ?? (
          <Button>
            <Plus /> Add rule
          </Button>
        )}
      </span>
      <Dialog open={open} onOpenChange={setOpen}>
        <DialogContent className="sm:max-w-xl">
          <DialogHeader>
            <DialogTitle>Add firewall rule</DialogTitle>
            <DialogDescription>
              {backend === "ufw" ? "UFW" : "firewalld"} · Allow rules are appended; block rules are placed first so they take effect.
            </DialogDescription>
          </DialogHeader>
          <div className="grid grid-cols-2 gap-2 sm:grid-cols-3">
            {TEMPLATES.map((t) => (
              <button
                key={t.id}
                type="button"
                onClick={() => pick(t.id)}
                className={cn(
                  "flex items-start gap-2 rounded-md border p-2.5 text-left transition-colors",
                  template === t.id ? "border-primary bg-primary/[0.05] ring-1 ring-primary" : "hover:bg-muted/50",
                )}
              >
                <t.icon className={cn("mt-0.5 size-4 shrink-0", template === t.id ? "text-primary" : "text-muted-foreground")} />
                <span className="min-w-0">
                  <span className="block text-[13px] font-medium">{t.label}</span>
                  <span className="block text-[11px] leading-tight text-muted-foreground">{t.hint}</span>
                </span>
              </button>
            ))}
          </div>
          <form
            id="fw-form"
            className="grid gap-3 sm:grid-cols-2"
            onSubmit={(e) => {
              e.preventDefault();
              if (!valid || multiNeedsProto) return;
              add.mutate(
                { ...form, port: form.port.replace(/\s/g, ""), source: form.source.trim() },
                { onSuccess: () => setOpen(false) },
              );
            }}
          >
            <div className="space-y-1.5">
              <Label className="text-[13px]">Action</Label>
              <NativeSelect value={form.action} onChange={(e) => setForm({ ...form, action: e.target.value as FwAction })}>
                <option value="allow">Allow</option>
                {backend === "ufw" && <option value="limit">Allow, rate-limited</option>}
                <option value="deny">Deny (drop silently)</option>
                <option value="reject">Reject (send refusal)</option>
              </NativeSelect>
            </div>
            <div className="space-y-1.5">
              <Label className="text-[13px]">Protocol</Label>
              <NativeSelect value={form.proto} onChange={(e) => setForm({ ...form, proto: e.target.value as FwProto })}>
                <option value="tcp">TCP</option>
                <option value="udp">UDP</option>
                <option value="any">TCP + UDP</option>
              </NativeSelect>
            </div>
            <div className="space-y-1.5">
              <Label className="text-[13px]">Port(s)</Label>
              <Input value={form.port} onChange={(e) => setForm({ ...form, port: e.target.value })} placeholder="3306 · 6000:6010 · 80,443 · empty = all" className="font-mono" />
              {!portOk && <p className="text-xs text-destructive">Use 3306, 6000:6010 or 80,443.</p>}
              {multiNeedsProto && <p className="text-xs text-destructive">Ranges and lists need TCP or UDP.</p>}
            </div>
            <div className="space-y-1.5">
              <Label className="text-[13px]">Source {tpl.needsSource && <span className="text-destructive">*</span>}</Label>
              <Input value={form.source} onChange={(e) => setForm({ ...form, source: e.target.value })} placeholder="203.0.113.10 · 10.0.0.0/24 · empty = anywhere" className="font-mono" />
              {!sourceOk && <p className="text-xs text-destructive">Enter an IPv4/IPv6 address or CIDR range.</p>}
            </div>
            <div className="space-y-1.5 sm:col-span-2">
              <Label className="text-[13px]">Comment</Label>
              <Input value={form.comment} onChange={(e) => setForm({ ...form, comment: e.target.value })} placeholder="What is this rule for?" maxLength={60} />
            </div>
          </form>
          {form.port.split(",").includes("3306") && form.source === "" && form.action !== "deny" && form.action !== "reject" && (
            <p className="rounded-md border border-warning/40 bg-warning/10 p-2.5 text-xs">
              Opening 3306 to the whole internet exposes MariaDB to password-guessing. Prefer specific IPs.
            </p>
          )}
          <DialogFooter>
            <Button variant="outline" onClick={() => setOpen(false)}>
              Cancel
            </Button>
            <Button type="submit" form="fw-form" disabled={!valid || multiNeedsProto || add.isPending}>
              {add.isPending && <Loader2 className="animate-spin" />} Add rule
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>
    </>
  );
}
