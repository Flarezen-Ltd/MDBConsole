"use client";

import { useState } from "react";
import { keepPreviousData, useQuery } from "@tanstack/react-query";
import { ChevronLeft, ChevronRight, Search } from "lucide-react";
import { api } from "@/lib/api";
import { formatTime } from "@/lib/format";
import { PageHeader } from "@/components/panel/page-header";
import { PanelCard } from "@/components/panel/panel-card";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Badge } from "@/components/ui/badge";
import { NativeSelect } from "@/components/ui/native-select";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "@/components/ui/table";

interface Entry {
  id: number;
  ts: number;
  user: string | null;
  ip: string | null;
  action: string;
  detail: string | null;
}

const PAGE = 50;
const GROUPS = [
  ["", "All activity"],
  ["auth", "Sign-in & security"],
  ["backup", "Backups & restore"],
  ["config", "Configuration"],
  ["db", "Databases"],
  ["user", "Database users"],
  ["firewall", "Firewall"],
  ["mariadb", "MariaDB server"],
  ["pma", "phpMyAdmin"],
  ["tls", "HTTPS certificate"],
  ["update", "Updates"],
] as const;

function tone(action: string): "destructive" | "default" | "secondary" {
  if (/failed|drop|delete|uninstall|rollback|revert|kill|disabled/.test(action)) return "destructive";
  if (/login|create|install|enabled|issue|apply/.test(action)) return "default";
  return "secondary";
}

export default function AuditPage() {
  const [group, setGroup] = useState("");
  const [q, setQ] = useState("");
  const [applied, setApplied] = useState("");
  const [page, setPage] = useState(0);

  const { data, isFetching } = useQuery({
    queryKey: ["audit", group, applied, page],
    queryFn: () => api.get<{ total: number; items: Entry[] }>(`/audit?limit=${PAGE}&offset=${page * PAGE}&action=${encodeURIComponent(group)}&q=${encodeURIComponent(applied)}`),
    placeholderData: keepPreviousData,
  });
  const total = data?.total ?? 0;
  const pages = Math.max(1, Math.ceil(total / PAGE));

  return (
    <>
      <PageHeader title="Audit log" description="Every sign-in and every change made through the panel." />
      <PanelCard
        bodyClassName="p-0"
        title={`${total.toLocaleString()} event${total === 1 ? "" : "s"}`}
        action={
          <form
            className="flex flex-wrap items-center gap-2"
            onSubmit={(e) => {
              e.preventDefault();
              setApplied(q.trim());
              setPage(0);
            }}
          >
            <NativeSelect
              value={group}
              onChange={(e) => {
                setGroup(e.target.value);
                setPage(0);
              }}
              className="h-8 w-44"
            >
              {GROUPS.map(([v, l]) => (
                <option key={v} value={v}>
                  {l}
                </option>
              ))}
            </NativeSelect>
            <div className="relative">
              <Search className="pointer-events-none absolute top-2 left-2 size-4 text-muted-foreground" />
              <Input value={q} onChange={(e) => setQ(e.target.value)} placeholder="Search user, IP, detail" className="h-8 w-52 pl-8" />
            </div>
          </form>
        }
      >
        <div className={isFetching ? "opacity-70 transition-opacity" : ""}>
          <Table>
            <TableHeader>
              <TableRow>
                <TableHead className="w-44">Time</TableHead>
                <TableHead>Action</TableHead>
                <TableHead>User</TableHead>
                <TableHead>IP</TableHead>
                <TableHead>Detail</TableHead>
              </TableRow>
            </TableHeader>
            <TableBody>
              {data?.items.map((e) => (
                <TableRow key={e.id}>
                  <TableCell className="text-xs whitespace-nowrap text-muted-foreground">{formatTime(e.ts)}</TableCell>
                  <TableCell>
                    <Badge variant={tone(e.action)} className="font-mono text-[11px]">
                      {e.action}
                    </Badge>
                  </TableCell>
                  <TableCell className="text-[13px]">{e.user ?? <span className="text-muted-foreground">—</span>}</TableCell>
                  <TableCell className="font-mono text-xs">{e.ip ?? "—"}</TableCell>
                  <TableCell className="max-w-72 truncate text-xs text-muted-foreground" title={e.detail ?? ""}>
                    {e.detail}
                  </TableCell>
                </TableRow>
              ))}
              {data && data.items.length === 0 && (
                <TableRow>
                  <TableCell colSpan={5} className="py-10 text-center text-sm text-muted-foreground">
                    No matching events.
                  </TableCell>
                </TableRow>
              )}
            </TableBody>
          </Table>
        </div>
        <div className="flex items-center justify-between border-t px-4 py-2.5 text-xs text-muted-foreground">
          <span>
            Page {page + 1} of {pages}
          </span>
          <div className="flex gap-1">
            <Button variant="outline" size="icon-sm" disabled={page === 0} onClick={() => setPage((p) => p - 1)} aria-label="Previous page">
              <ChevronLeft />
            </Button>
            <Button variant="outline" size="icon-sm" disabled={page + 1 >= pages} onClick={() => setPage((p) => p + 1)} aria-label="Next page">
              <ChevronRight />
            </Button>
          </div>
        </div>
      </PanelCard>
    </>
  );
}
