"use client";

import { PageHeader } from "@/components/panel/page-header";
import { useMe } from "@/hooks/use-me";
import { EmailCard } from "@/components/settings/email-card";
import { PasswordCard } from "@/components/settings/password-card";
import { TwoFaCard } from "@/components/settings/twofa-card";
import { TlsCard } from "@/components/settings/tls-card";
import { UpdateCard } from "@/components/settings/update-card";

export default function SettingsPage() {
  const { can, me } = useMe();
  return (
    <>
      <PageHeader title="Settings" description={me ? `Signed in as ${me.email || me.username} · ${me.role}` : "Account security, HTTPS and panel updates."} />
      <div className="grid max-w-3xl gap-4">
        <EmailCard />
        <PasswordCard />
        <TwoFaCard />
        {can("system.manage") && <TlsCard />}
        {can("system.manage") && <UpdateCard />}
      </div>
    </>
  );
}
