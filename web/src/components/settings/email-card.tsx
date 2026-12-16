"use client";

import { useState } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { toast } from "sonner";
import { Loader2, Mail } from "lucide-react";
import { api, ApiError } from "@/lib/api";
import { useMe } from "@/hooks/use-me";
import { PanelCard } from "@/components/panel/panel-card";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";

/** The email address is what the account signs in with. */
export function EmailCard() {
  const { me } = useMe();
  const qc = useQueryClient();
  const [email, setEmail] = useState("");
  const [password, setPassword] = useState("");
  const [busy, setBusy] = useState(false);

  async function submit(e: React.FormEvent) {
    e.preventDefault();
    setBusy(true);
    try {
      await api.post("/auth/email", { email, password });
      toast.success("Email saved. Use it the next time you sign in.");
      setEmail("");
      setPassword("");
      qc.invalidateQueries({ queryKey: ["me"] });
    } catch (err) {
      toast.error(err instanceof ApiError ? err.message : "Could not save the email address");
    } finally {
      setBusy(false);
    }
  }

  return (
    <PanelCard
      title="Email address"
      description={me?.email ? `You sign in with ${me.email}.` : "You sign in with your email address. Add one to continue."}
    >
      <form onSubmit={submit} className="space-y-4">
        <div className="grid gap-4 sm:grid-cols-2">
          <div className="space-y-1.5">
            <Label htmlFor="em-new">{me?.email ? "New email address" : "Email address"}</Label>
            <Input id="em-new" type="email" autoComplete="email" value={email} onChange={(e) => setEmail(e.target.value)} placeholder="you@company.com" required />
          </div>
          <div className="space-y-1.5">
            <Label htmlFor="em-pass">Current password</Label>
            <Input id="em-pass" type="password" autoComplete="current-password" value={password} onChange={(e) => setPassword(e.target.value)} required />
          </div>
        </div>
        <Button type="submit" disabled={busy}>
          {busy ? <Loader2 className="animate-spin" /> : <Mail />} {me?.email ? "Change email" : "Save email"}
        </Button>
      </form>
    </PanelCard>
  );
}
