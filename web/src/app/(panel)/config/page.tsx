"use client";

import Link from "next/link";
import { useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { Database } from "lucide-react";
import { api } from "@/lib/api";
import type { VarInfo } from "@/lib/types";
import { useMariaDbStatus } from "@/hooks/use-mariadb";
import { PageHeader } from "@/components/panel/page-header";
import { VariablesTable } from "@/components/config/variables-table";
import { FileEditor } from "@/components/config/file-editor";
import { ConfigHistory } from "@/components/config/history";
import { Recommendations } from "@/components/config/recommendations";
import { RestartBanner } from "@/components/config/restart-banner";
import { Button } from "@/components/ui/button";
import { Skeleton } from "@/components/ui/skeleton";
import { Tabs, TabsContent, TabsList, TabsTrigger } from "@/components/ui/tabs";

function VariablesTab() {
  const { data, isLoading, error } = useQuery({
    queryKey: ["config-variables"],
    queryFn: () => api.get<{ variables: VarInfo[]; pending_restart: string[] }>("/config/variables"),
  });
  if (error) return <p className="text-[13px] text-destructive">{(error as Error).message}</p>;
  if (isLoading || !data) return <Skeleton className="h-96 rounded-lg" />;
  return <VariablesTable variables={data.variables} />;
}

export default function ConfigPage() {
  const [tab, setTab] = useState("variables");
  const { data: status } = useMariaDbStatus(10_000);
  const running = status?.service.active_state === "active";

  return (
    <>
      <PageHeader title="Configuration" description="Every MariaDB setting — validated, applied live where possible and versioned." />
      {status && !status.installed ? (
        <div className="flex flex-col items-center gap-3 rounded-lg border bg-card px-4 py-14 text-center">
          <Database className="size-6 text-muted-foreground" />
          <p className="text-sm font-medium">MariaDB is not installed</p>
          <Button nativeButton={false} render={<Link href="/mariadb" />}>
            Install MariaDB
          </Button>
        </div>
      ) : (
        <>
          <RestartBanner pending={status?.pending_restart ?? []} />
          <Tabs value={tab} onValueChange={(v) => setTab(String(v))}>
            <TabsList variant="line" className="mb-4 h-9 w-full justify-start overflow-x-auto rounded-none border-b p-0 [scrollbar-width:none] [&::-webkit-scrollbar]:hidden">
              <TabsTrigger value="variables" className="flex-none px-3">Variables</TabsTrigger>
              <TabsTrigger value="tuning" className="flex-none px-3">Recommendations</TabsTrigger>
              <TabsTrigger value="files" className="flex-none px-3">Config files</TabsTrigger>
              <TabsTrigger value="history" className="flex-none px-3">History</TabsTrigger>
            </TabsList>
            {!running && status && (tab === "variables" || tab === "tuning") && (
              <div className="mb-4 rounded-lg border border-warning/40 bg-warning/10 px-4 py-3 text-[13px]">
                MariaDB is not running — live variables are unavailable. You can still edit the config files.
              </div>
            )}
            <TabsContent value="variables">{running && <VariablesTab />}</TabsContent>
            <TabsContent value="tuning">{running && <Recommendations />}</TabsContent>
            <TabsContent value="files">
              <FileEditor />
            </TabsContent>
            <TabsContent value="history">
              <ConfigHistory />
            </TabsContent>
          </Tabs>
        </>
      )}
    </>
  );
}
