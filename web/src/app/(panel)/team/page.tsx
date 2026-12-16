"use client";

import { PageHeader } from "@/components/panel/page-header";
import { Tabs, TabsContent, TabsList, TabsTrigger } from "@/components/ui/tabs";
import { UsersTab } from "@/components/team/users-tab";
import { RolesTab } from "@/components/team/roles-tab";

export default function TeamPage() {
  return (
    <>
      <PageHeader title="Team & roles" description="Who can sign in, and what each role is allowed to do." />
      <Tabs defaultValue="people" className="max-w-4xl">
        <TabsList>
          <TabsTrigger value="people">People</TabsTrigger>
          <TabsTrigger value="roles">Roles</TabsTrigger>
        </TabsList>
        <TabsContent value="people">
          <UsersTab />
        </TabsContent>
        <TabsContent value="roles">
          <RolesTab />
        </TabsContent>
      </Tabs>
    </>
  );
}
