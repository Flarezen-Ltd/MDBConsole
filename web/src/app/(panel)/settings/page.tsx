"use client";

import { PageHeader } from "@/components/panel/page-header";
import { PasswordCard } from "@/components/settings/password-card";
import { TwoFaCard } from "@/components/settings/twofa-card";
import { TlsCard } from "@/components/settings/tls-card";
import { UpdateCard } from "@/components/settings/update-card";

export default function SettingsPage() {
  return (
    <>
      <PageHeader title="Settings" description="Account security, HTTPS and panel updates." />
      <div className="grid max-w-3xl gap-4">
        <PasswordCard />
        <TwoFaCard />
        <TlsCard />
        <UpdateCard />
      </div>
    </>
  );
}
