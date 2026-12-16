"use client";

import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { toast } from "sonner";
import { Copy, Download, Loader2, ShieldCheck, ShieldOff } from "lucide-react";
import { api, ApiError } from "@/lib/api";
import { PanelCard } from "@/components/panel/panel-card";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { Badge } from "@/components/ui/badge";
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog";

interface Status {
  enabled: boolean;
  recovery_remaining: number;
}
interface Setup {
  secret: string;
  uri: string;
  qr_svg: string | null;
}

const err = (e: unknown, fallback: string) => (e instanceof ApiError ? e.message : fallback);

function RecoveryCodes({ codes, onClose }: { codes: string[] | null; onClose: () => void }) {
  const text = (codes ?? []).join("\n");
  return (
    <Dialog open={!!codes} onOpenChange={(o) => !o && onClose()}>
      <DialogContent className="sm:max-w-md">
        <DialogHeader>
          <DialogTitle>Save your recovery codes</DialogTitle>
          <DialogDescription>
            Each code works once if you lose your phone. They are shown only now — store them somewhere safe (a password manager, not this server).
          </DialogDescription>
        </DialogHeader>
        <div className="grid grid-cols-2 gap-2 rounded-md border bg-muted/40 p-3 font-mono text-sm">
          {codes?.map((c) => (
            <span key={c}>{c}</span>
          ))}
        </div>
        <DialogFooter>
          <Button
            variant="outline"
            onClick={() => {
              navigator.clipboard.writeText(text).then(() => toast.success("Copied"));
            }}
          >
            <Copy /> Copy
          </Button>
          <Button
            variant="outline"
            onClick={() => {
              const a = document.createElement("a");
              a.href = URL.createObjectURL(new Blob([text + "\n"], { type: "text/plain" }));
              a.download = "mdbpanel-recovery-codes.txt";
              a.click();
            }}
          >
            <Download /> Download
          </Button>
          <Button onClick={onClose}>I saved them</Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}

export function TwoFaCard() {
  const qc = useQueryClient();
  const { data } = useQuery({ queryKey: ["2fa"], queryFn: () => api.get<Status>("/auth/2fa") });
  const [dialog, setDialog] = useState<"setup" | "disable" | "recovery" | null>(null);
  const [password, setPassword] = useState("");
  const [code, setCode] = useState("");
  const [setup, setSetup] = useState<Setup | null>(null);
  const [codes, setCodes] = useState<string[] | null>(null);

  const close = () => {
    setDialog(null);
    setPassword("");
    setCode("");
    setSetup(null);
  };
  const refresh = () => {
    qc.invalidateQueries({ queryKey: ["2fa"] });
    qc.invalidateQueries({ queryKey: ["me"] });
  };

  const start = useMutation({
    mutationFn: () => api.post<Setup>("/auth/2fa/setup", { password }),
    onSuccess: (s) => {
      setSetup(s);
      setPassword("");
    },
    onError: (e) => toast.error(err(e, "Could not start setup")),
  });
  const enable = useMutation({
    mutationFn: () => api.post<{ recovery_codes: string[] }>("/auth/2fa/enable", { code }),
    onSuccess: (r) => {
      close();
      setCodes(r.recovery_codes);
      refresh();
      toast.success("Two-factor authentication is on");
    },
    onError: (e) => toast.error(err(e, "Invalid code")),
  });
  const disable = useMutation({
    mutationFn: () => api.post("/auth/2fa/disable", { password, code }),
    onSuccess: () => {
      close();
      refresh();
      toast.success("Two-factor authentication is off");
    },
    onError: (e) => toast.error(err(e, "Could not disable")),
  });
  const regen = useMutation({
    mutationFn: () => api.post<{ recovery_codes: string[] }>("/auth/2fa/recovery", { password, code }),
    onSuccess: (r) => {
      close();
      setCodes(r.recovery_codes);
      refresh();
    },
    onError: (e) => toast.error(err(e, "Could not generate codes")),
  });

  const enabled = data?.enabled;
  return (
    <PanelCard
      title="Two-factor authentication"
      description="Require a code from an authenticator app (Google Authenticator, 1Password, Authy…) at sign-in."
      action={enabled !== undefined && <Badge variant={enabled ? "default" : "secondary"}>{enabled ? "On" : "Off"}</Badge>}
    >
      {enabled ? (
        <div className="space-y-3">
          <p className="text-[13px] text-muted-foreground">
            {data?.recovery_remaining} unused recovery code{data?.recovery_remaining === 1 ? "" : "s"} left.
          </p>
          <div className="flex flex-wrap gap-2">
            <Button variant="outline" onClick={() => setDialog("recovery")}>
              New recovery codes
            </Button>
            <Button variant="outline" className="text-destructive" onClick={() => setDialog("disable")}>
              <ShieldOff /> Turn off
            </Button>
          </div>
        </div>
      ) : (
        <Button onClick={() => setDialog("setup")}>
          <ShieldCheck /> Set up 2FA
        </Button>
      )}

      <Dialog open={dialog === "setup"} onOpenChange={(o) => !o && close()}>
        <DialogContent className="sm:max-w-md">
          <DialogHeader>
            <DialogTitle>Set up two-factor authentication</DialogTitle>
            <DialogDescription>{setup ? "Scan the QR code, then enter the 6-digit code it shows." : "Confirm your password to begin."}</DialogDescription>
          </DialogHeader>
          {setup ? (
            <form
              className="space-y-4"
              onSubmit={(e) => {
                e.preventDefault();
                enable.mutate();
              }}
            >
              {setup.qr_svg && (
                <div
                  className="mx-auto size-48 overflow-hidden rounded-md border bg-white [&>svg]:size-full"
                  // Generated by the panel itself from the otpauth URI.
                  dangerouslySetInnerHTML={{ __html: setup.qr_svg }}
                />
              )}
              <p className="text-center text-xs text-muted-foreground">
                Can&apos;t scan? Enter this key manually:
                <br />
                <code className="font-mono text-[13px] break-all text-foreground select-all">{setup.secret}</code>
              </p>
              <div className="space-y-1.5">
                <Label htmlFor="totp">6-digit code</Label>
                <Input id="totp" inputMode="numeric" autoComplete="one-time-code" value={code} onChange={(e) => setCode(e.target.value)} className="font-mono tracking-widest" required autoFocus />
              </div>
              <DialogFooter>
                <Button type="submit" disabled={enable.isPending}>
                  {enable.isPending && <Loader2 className="animate-spin" />} Turn on
                </Button>
              </DialogFooter>
            </form>
          ) : (
            <form
              className="space-y-4"
              onSubmit={(e) => {
                e.preventDefault();
                start.mutate();
              }}
            >
              <div className="space-y-1.5">
                <Label htmlFor="pw">Password</Label>
                <Input id="pw" type="password" autoComplete="current-password" value={password} onChange={(e) => setPassword(e.target.value)} required autoFocus />
              </div>
              <DialogFooter>
                <Button type="submit" disabled={start.isPending}>
                  {start.isPending && <Loader2 className="animate-spin" />} Continue
                </Button>
              </DialogFooter>
            </form>
          )}
        </DialogContent>
      </Dialog>

      {(["disable", "recovery"] as const).map((kind) => (
        <Dialog key={kind} open={dialog === kind} onOpenChange={(o) => !o && close()}>
          <DialogContent className="sm:max-w-md">
            <DialogHeader>
              <DialogTitle>{kind === "disable" ? "Turn off two-factor authentication" : "Generate new recovery codes"}</DialogTitle>
              <DialogDescription>
                {kind === "disable" ? "Sign-in will need only your password." : "The old codes stop working."} Confirm with your password and a current code.
              </DialogDescription>
            </DialogHeader>
            <form
              className="space-y-4"
              onSubmit={(e) => {
                e.preventDefault();
                (kind === "disable" ? disable : regen).mutate();
              }}
            >
              <div className="space-y-1.5">
                <Label htmlFor={`pw-${kind}`}>Password</Label>
                <Input id={`pw-${kind}`} type="password" autoComplete="current-password" value={password} onChange={(e) => setPassword(e.target.value)} required />
              </div>
              <div className="space-y-1.5">
                <Label htmlFor={`code-${kind}`}>Authentication code</Label>
                <Input id={`code-${kind}`} autoComplete="one-time-code" value={code} onChange={(e) => setCode(e.target.value)} className="font-mono tracking-widest" required />
              </div>
              <DialogFooter>
                <Button type="submit" variant={kind === "disable" ? "destructive" : "default"} disabled={disable.isPending || regen.isPending}>
                  {kind === "disable" ? "Turn off" : "Generate"}
                </Button>
              </DialogFooter>
            </form>
          </DialogContent>
        </Dialog>
      ))}

      <RecoveryCodes codes={codes} onClose={() => setCodes(null)} />
    </PanelCard>
  );
}
