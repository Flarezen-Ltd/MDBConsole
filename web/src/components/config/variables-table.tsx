"use client";

import { useMemo, useState } from "react";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { toast } from "sonner";
import { Loader2, Pencil, RotateCcw, Search, Undo2, X } from "lucide-react";
import { api, ApiError } from "@/lib/api";
import type { ChangeResult, VarInfo } from "@/lib/types";
import { cn } from "@/lib/utils";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Switch } from "@/components/ui/switch";
import { displayValue, ValueEditor } from "./value-editor";

const PAGE = 80;

function KindBadge({ v }: { v: VarInfo }) {
  if (!v.editable) return <span className="rounded border px-1.5 py-px text-[10px] text-muted-foreground">Read-only</span>;
  if (v.dynamic)
    return <span className="rounded border border-primary/30 bg-primary/10 px-1.5 py-px text-[10px] font-medium text-primary">Live</span>;
  return (
    <span className="rounded border border-warning/40 bg-warning/10 px-1.5 py-px text-[10px] font-medium text-amber-700 dark:text-warning">
      Restart
    </span>
  );
}

function isModified(v: VarInfo) {
  return v.value != null && v.default != null && v.value !== v.default && v.origin !== "COMPILE-TIME" && v.origin !== "AUTO";
}

export function VariablesTable({ variables }: { variables: VarInfo[] }) {
  const qc = useQueryClient();
  const [q, setQ] = useState("");
  const [cat, setCat] = useState<string>("All");
  const [modifiedOnly, setModifiedOnly] = useState(false);
  const [editableOnly, setEditableOnly] = useState(true);
  const [limit, setLimit] = useState(PAGE);
  const [editing, setEditing] = useState<string | null>(null);
  const [drafts, setDrafts] = useState<Record<string, string>>({});
  const [persist, setPersist] = useState(true);

  const categories = useMemo(() => {
    const counts = new Map<string, number>();
    for (const v of variables) counts.set(v.category, (counts.get(v.category) ?? 0) + 1);
    return [["All", variables.length] as const, ...[...counts.entries()].sort((a, b) => b[1] - a[1])];
  }, [variables]);

  const rows = useMemo(() => {
    const needle = q.trim().toLowerCase().replace(/-/g, "_");
    return variables.filter(
      (v) =>
        (cat === "All" || v.category === cat) &&
        (!modifiedOnly || isModified(v) || v.pending != null || v.name in drafts) &&
        (!editableOnly || v.editable) &&
        (!needle || v.name.includes(needle) || v.comment.toLowerCase().includes(needle)),
    );
  }, [variables, q, cat, modifiedOnly, editableOnly, drafts]);

  const draftCount = Object.keys(drafts).length;

  const apply = useMutation({
    mutationFn: () =>
      api.post<ChangeResult[]>("/config/variables", {
        changes: Object.entries(drafts).map(([name, value]) => ({ name, value })),
        persist,
      }),
    onSuccess: (results) => {
      const failed = results.filter((r) => !r.ok || r.error);
      const restart = results.filter((r) => r.ok && r.restart_required).length;
      const live = results.filter((r) => r.ok && r.applied_live).length;
      if (live) toast.success(`${live} setting${live > 1 ? "s" : ""} applied live${persist ? " and saved" : ""}`);
      if (restart) toast.warning(`${restart} setting${restart > 1 ? "s" : ""} saved — restart MariaDB to apply`);
      for (const f of failed) toast.error(`${f.name}: ${f.error}`);
      setDrafts((d) => Object.fromEntries(Object.entries(d).filter(([k]) => failed.some((f) => f.name === k && !f.ok))));
      setEditing(null);
      qc.invalidateQueries({ queryKey: ["config-variables"] });
      qc.invalidateQueries({ queryKey: ["mariadb-status"] });
      qc.invalidateQueries({ queryKey: ["config-history"] });
    },
    onError: (e) => toast.error(e instanceof ApiError ? e.message : "Apply failed"),
  });

  const setDraft = (v: VarInfo, value: string) =>
    setDrafts((d) => {
      const next = { ...d };
      if (value === (v.value ?? "")) delete next[v.name];
      else next[v.name] = value;
      return next;
    });

  return (
    <div className="space-y-3">
      <div className="flex flex-wrap items-center gap-3">
        <div className="relative min-w-60 flex-1 sm:max-w-sm">
          <Search className="absolute top-1/2 left-2.5 size-3.5 -translate-y-1/2 text-muted-foreground" />
          <Input value={q} onChange={(e) => { setQ(e.target.value); setLimit(PAGE); }} placeholder="Search variables or descriptions…" className="pl-8" />
        </div>
        <label className="flex items-center gap-2 text-xs text-muted-foreground">
          <Switch size="sm" checked={modifiedOnly} onCheckedChange={(v) => { setModifiedOnly(v); setLimit(PAGE); }} /> Changed from default
        </label>
        <label className="flex items-center gap-2 text-xs text-muted-foreground">
          <Switch size="sm" checked={editableOnly} onCheckedChange={(v) => { setEditableOnly(v); setLimit(PAGE); }} /> Editable only
        </label>
        <span className="ml-auto text-xs text-muted-foreground">{rows.length} variables</span>
      </div>

      <div className="-mx-1 flex gap-1.5 overflow-x-auto px-1 pb-1 [scrollbar-width:none] [&::-webkit-scrollbar]:hidden">
        {categories.map(([c, n]) => (
          <button
            key={c}
            type="button"
            onClick={() => { setCat(c); setLimit(PAGE); }}
            className={cn(
              "shrink-0 rounded-full border px-2.5 py-1 text-xs whitespace-nowrap transition-colors",
              cat === c ? "border-primary bg-primary text-primary-foreground" : "bg-card text-muted-foreground hover:text-foreground",
            )}
          >
            {c} <span className="opacity-70">{n}</span>
          </button>
        ))}
      </div>

      <section className="overflow-hidden rounded-lg border bg-card">
        <div className="hidden grid-cols-[minmax(0,1.6fr)_minmax(0,1fr)_minmax(0,0.8fr)_5rem_4.5rem] gap-4 border-b px-4 py-2 text-xs font-medium text-muted-foreground md:grid">
          <span>Variable</span>
          <span>Current value</span>
          <span>Default</span>
          <span>Applies</span>
          <span />
        </div>
        <ul className="divide-y">
          {rows.slice(0, limit).map((v) => {
            const draft = drafts[v.name];
            const isEditing = editing === v.name;
            return (
              <li key={v.name} className={cn("px-4 py-2.5", draft !== undefined && "bg-primary/[0.04]")}>
                <div className="grid items-center gap-x-4 gap-y-1 md:grid-cols-[minmax(0,1.6fr)_minmax(0,1fr)_minmax(0,0.8fr)_5rem_4.5rem]">
                  <div className="min-w-0">
                    <p className="truncate font-mono text-[13px] font-medium">{v.name}</p>
                    <p className="line-clamp-1 text-xs text-muted-foreground" title={v.comment}>
                      {v.comment || v.vtype}
                    </p>
                  </div>
                  <div className="min-w-0 font-mono text-[13px]">
                    {draft !== undefined ? (
                      <span className="block truncate">
                        <span className="text-muted-foreground line-through">{displayValue(v, v.value)}</span>{" "}
                        <span className="font-medium text-primary">→ {displayValue(v, draft)}</span>
                      </span>
                    ) : (
                      <span className={cn("block truncate", isModified(v) && "font-medium")} title={v.value ?? ""}>
                        {displayValue(v, v.value)}
                      </span>
                    )}
                    {v.pending != null && (
                      <span className="block truncate text-[11px] text-amber-700 dark:text-warning">after restart: {v.pending}</span>
                    )}
                  </div>
                  <span className="truncate font-mono text-xs text-muted-foreground" title={v.default ?? ""}>
                    <span className="md:hidden">default </span>
                    {displayValue(v, v.default)}
                  </span>
                  <span>
                    <KindBadge v={v} />
                  </span>
                  <span className="flex justify-end gap-0.5">
                    {draft !== undefined && (
                      <Button variant="ghost" size="icon-xs" aria-label="Discard change" onClick={() => setDraft(v, v.value ?? "")}>
                        <Undo2 />
                      </Button>
                    )}
                    {v.editable && (
                      <Button
                        variant="ghost"
                        size="icon-xs"
                        aria-label={isEditing ? "Close editor" : `Edit ${v.name}`}
                        onClick={() => setEditing(isEditing ? null : v.name)}
                      >
                        {isEditing ? <X /> : <Pencil />}
                      </Button>
                    )}
                  </span>
                </div>
                {isEditing && (
                  <div className="mt-3 flex flex-wrap items-center gap-3 rounded-md border bg-muted/40 p-3">
                    <ValueEditor v={v} value={draft ?? v.value ?? ""} onChange={(val) => setDraft(v, val)} />
                    {v.default != null && (
                      <Button variant="ghost" size="xs" onClick={() => setDraft(v, v.default ?? "")}>
                        <RotateCcw /> Default
                      </Button>
                    )}
                    <p className="w-full text-xs text-muted-foreground">
                      {v.dynamic ? "Takes effect immediately." : "Saved to the config file; takes effect after a MariaDB restart."}
                      {v.source_path && ` Currently set in ${v.source_path}.`}
                    </p>
                  </div>
                )}
              </li>
            );
          })}
        </ul>
        {rows.length > limit && (
          <div className="border-t p-2 text-center">
            <Button variant="ghost" size="sm" onClick={() => setLimit((l) => l + PAGE)}>
              Show {Math.min(PAGE, rows.length - limit)} more
            </Button>
          </div>
        )}
        {rows.length === 0 && <p className="px-4 py-10 text-center text-[13px] text-muted-foreground">No variables match.</p>}
      </section>

      {draftCount > 0 && (
        <div className="sticky bottom-4 z-10 flex flex-wrap items-center gap-3 rounded-lg border bg-card/95 p-3 shadow-lg backdrop-blur">
          <span className="text-[13px] font-medium">
            {draftCount} pending change{draftCount > 1 && "s"}
          </span>
          <span className="hidden truncate font-mono text-xs text-muted-foreground lg:block">
            {Object.entries(drafts)
              .map(([k, v]) => `${k}=${v}`)
              .join(", ")}
          </span>
          <label className="ml-auto flex items-center gap-2 text-xs text-muted-foreground">
            <Switch size="sm" checked={persist} onCheckedChange={setPersist} /> Save to config
          </label>
          <Button variant="ghost" onClick={() => setDrafts({})}>
            Discard
          </Button>
          <Button disabled={apply.isPending} onClick={() => apply.mutate()}>
            {apply.isPending && <Loader2 className="animate-spin" />} Apply changes
          </Button>
        </div>
      )}
    </div>
  );
}
