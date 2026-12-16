"use client";

import { PageHeader } from "@/components/panel/page-header";
import { Skeleton } from "@/components/ui/skeleton";
import { PhotoCard } from "@/components/profile/photo-card";
import { DetailsCard } from "@/components/profile/details-card";
import { useMe } from "@/hooks/use-me";

export default function ProfilePage() {
  const { me } = useMe();
  if (!me) return <Skeleton className="h-64" />;
  return (
    <>
      <PageHeader title="Your profile" description={`${me.email || me.username} · ${me.role}`} />
      <div className="grid max-w-3xl gap-4">
        <PhotoCard me={me} />
        {/* Re-mounted when the saved values change so the form starts from them. */}
        <DetailsCard key={`${me.full_name}|${me.job_title}|${me.phone}`} me={me} />
      </div>
    </>
  );
}
