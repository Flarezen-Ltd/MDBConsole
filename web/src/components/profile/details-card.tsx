"use client";

import Link from "next/link";
import { useState } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { toast } from "sonner";
import { Loader2, Save } from "lucide-react";
import { api, ApiError } from "@/lib/api";
import type { Me } from "@/lib/types";
import { PanelCard } from "@/components/panel/panel-card";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";

export function DetailsCard({ me }: { me: Me }) {
  const qc = useQueryClient();
  const [name, setName] = useState(me.full_name);
  const [title, setTitle] = useState(me.job_title);
  const [phone, setPhone] = useState(me.phone);
  const [busy, setBusy] = useState(false);
  const dirty = name !== me.full_name || title !== me.job_title || phone !== me.phone;

  async function save(e: React.FormEvent) {
    e.preventDefault();
    setBusy(true);
    try {
      await api.post("/auth/profile", { full_name: name, job_title: title, phone });
      toast.success("Profile saved");
      await qc.invalidateQueries({ queryKey: ["me"] });
    } catch (err) {
      toast.error(err instanceof ApiError ? err.message : "Could not save your profile");
    } finally {
      setBusy(false);
    }
  }

  return (
    <PanelCard title="Details" description="Your name appears at the top right instead of your email once you set it.">
      <form onSubmit={save} className="space-y-4">
        <div className="grid gap-4 sm:grid-cols-2">
          <div className="space-y-1.5">
            <Label htmlFor="pf-name">Full name</Label>
            <Input id="pf-name" value={name} onChange={(e) => setName(e.target.value)} maxLength={80} placeholder="Alice Rahman" autoComplete="name" />
          </div>
          <div className="space-y-1.5">
            <Label htmlFor="pf-title">Job title</Label>
            <Input id="pf-title" value={title} onChange={(e) => setTitle(e.target.value)} maxLength={80} placeholder="Database administrator" autoComplete="organization-title" />
          </div>
          <div className="space-y-1.5">
            <Label htmlFor="pf-phone">Phone</Label>
            <Input id="pf-phone" type="tel" value={phone} onChange={(e) => setPhone(e.target.value)} maxLength={30} placeholder="+880 1XXX XXXXXX" autoComplete="tel" />
          </div>
          <div className="space-y-1.5">
            <Label htmlFor="pf-email">Email</Label>
            <Input id="pf-email" value={me.email || "Not set yet"} readOnly disabled />
            <p className="text-xs text-muted-foreground">
              You sign in with it. Change it under <Link href="/settings" className="text-primary underline underline-offset-2">Settings</Link>.
            </p>
          </div>
        </div>
        <div className="flex items-center justify-between gap-3 border-t pt-4">
          <p className="text-xs text-muted-foreground">
            Role: <strong className="font-medium text-foreground">{me.role}</strong>
          </p>
          <Button type="submit" disabled={busy || !dirty}>
            {busy ? <Loader2 className="animate-spin" /> : <Save />} Save changes
          </Button>
        </div>
      </form>
    </PanelCard>
  );
}
