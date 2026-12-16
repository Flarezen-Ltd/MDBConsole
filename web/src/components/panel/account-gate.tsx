"use client";

import { ShieldAlert } from "lucide-react";
import type { Me } from "@/lib/types";
import { EmailCard } from "@/components/settings/email-card";
import { PasswordCard } from "@/components/settings/password-card";
import { TwoFaCard } from "@/components/settings/twofa-card";

/** Shown instead of the panel while an account still has to choose a password or turn on 2FA. */
export function AccountGate({ me }: { me: Me }) {
  return (
    <div className="mx-auto max-w-xl space-y-4">
      <div className="flex items-start gap-3 rounded-lg border border-amber-500/30 bg-amber-500/5 p-4">
        <ShieldAlert className="mt-0.5 size-5 shrink-0 text-amber-600" />
        <div>
          <h1 className="text-base font-semibold">Secure your account to continue</h1>
          <p className="mt-1 text-[13px] text-muted-foreground">
            {me.email_required && "MDBConsole now signs in with an email address. Add yours to continue. "}
            {me.must_change_password && "An administrator set your password. Choose your own before using MDBConsole. "}
            {me.two_factor_required && `The ${me.role} role requires two-factor authentication. Set it up to continue.`}
          </p>
        </div>
      </div>
      {me.email_required && <EmailCard />}
      {!me.email_required && me.must_change_password && <PasswordCard />}
      {!me.email_required && me.two_factor_required && <TwoFaCard />}
    </div>
  );
}

export function NoAccess({ role }: { role: string }) {
  return (
    <div className="mx-auto max-w-md py-16 text-center">
      <ShieldAlert className="mx-auto size-8 text-muted-foreground" />
      <h1 className="mt-3 text-base font-semibold">You don&apos;t have access to this page</h1>
      <p className="mt-1 text-[13px] text-muted-foreground">
        Your role ({role}) doesn&apos;t include it. Ask an administrator if you need it.
      </p>
    </div>
  );
}
