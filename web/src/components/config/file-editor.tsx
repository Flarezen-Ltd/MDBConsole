"use client";

import { useMemo, useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { toast } from "sonner";
import CodeMirror from "@uiw/react-codemirror";
import { HighlightStyle, StreamLanguage, syntaxHighlighting } from "@codemirror/language";
import { tags as t } from "@lezer/highlight";
import { properties } from "@codemirror/legacy-modes/mode/properties";
import { EditorView } from "@codemirror/view";
import { FileCog, FileText, Loader2, RotateCw, Save } from "lucide-react";
import { api, ApiError } from "@/lib/api";
import type { ConfFile } from "@/lib/types";
import { formatBytes, timeAgo } from "@/lib/format";
import { cn } from "@/lib/utils";
import { Button } from "@/components/ui/button";
import { Skeleton } from "@/components/ui/skeleton";

const theme = EditorView.theme({
  "&": { fontSize: "12.5px", backgroundColor: "transparent", height: "100%" },
  ".cm-scroller": { fontFamily: "var(--font-geist-mono), ui-monospace, monospace", lineHeight: "1.6" },
  ".cm-gutters": { backgroundColor: "transparent", color: "var(--muted-foreground)", border: "none" },
  ".cm-activeLine, .cm-activeLineGutter": { backgroundColor: "color-mix(in oklch, var(--primary) 7%, transparent)" },
  ".cm-cursor": { borderLeftColor: "var(--primary)" },
  "&.cm-focused": { outline: "none" },
  ".cm-selectionBackground, &.cm-focused .cm-selectionBackground": { backgroundColor: "color-mix(in oklch, var(--primary) 22%, transparent) !important" },
  ".cm-content": { color: "var(--foreground)", caretColor: "var(--primary)" },
});
// Token colours for the ini/properties mode, using theme variables so both modes work.
const highlight = HighlightStyle.define([
  { tag: t.comment, color: "var(--muted-foreground)", fontStyle: "italic" },
  { tag: [t.heading, t.className], color: "var(--series-2)", fontWeight: "600" },
  { tag: [t.definition(t.variableName), t.variableName, t.propertyName, t.keyword], color: "var(--primary)" },
  { tag: [t.string, t.attributeValue, t.atom, t.number], color: "var(--foreground)" },
]);
const ini = StreamLanguage.define(properties);
const extensions = [ini, theme, syntaxHighlighting(highlight), EditorView.lineWrapping];

function Editor({ file, initial }: { file: ConfFile; initial: string }) {
  const qc = useQueryClient();
  const [text, setText] = useState(initial);
  const [error, setError] = useState<string | null>(null);
  const dirty = text !== initial;

  const save = useMutation({
    mutationFn: (restart: boolean) => api.post("/config/file", { path: file.path, content: text, restart }),
    onSuccess: (_d, restart) => {
      setError(null);
      toast.success(restart ? "Saved and MariaDB restarted" : "Saved — restart MariaDB for server settings to apply");
      qc.invalidateQueries({ queryKey: ["config-file", file.path] });
      qc.invalidateQueries({ queryKey: ["config-files"] });
      qc.invalidateQueries({ queryKey: ["config-history"] });
      qc.invalidateQueries({ queryKey: ["config-variables"] });
      qc.invalidateQueries({ queryKey: ["mariadb-status"] });
    },
    onError: (e) => {
      setError(e instanceof ApiError ? e.message : "Save failed");
      qc.invalidateQueries({ queryKey: ["config-history"] });
    },
  });

  return (
    <div className="flex min-h-[32rem] flex-col">
      <div className="flex flex-wrap items-center gap-2 border-b px-4 py-2.5">
        <div className="min-w-0 flex-1">
          <p className="truncate font-mono text-[13px] font-medium">{file.path}</p>
          <p className="text-xs text-muted-foreground">
            {file.target && <>→ {file.target} · </>}
            {file.managed ? "Managed by the panel" : "Package file — may be replaced by MariaDB upgrades; prefer the panel file"}
          </p>
        </div>
        {dirty && (
          <Button variant="ghost" size="sm" onClick={() => { setText(initial); setError(null); }}>
            Discard
          </Button>
        )}
        <Button variant="outline" size="sm" disabled={!dirty || save.isPending} onClick={() => save.mutate(false)}>
          {save.isPending && save.variables === false ? <Loader2 className="animate-spin" /> : <Save />} Save
        </Button>
        <Button size="sm" disabled={!dirty || save.isPending} onClick={() => save.mutate(true)}>
          {save.isPending && save.variables === true ? <Loader2 className="animate-spin" /> : <RotateCw />} Save & restart
        </Button>
      </div>
      {error && (
        <pre className="border-b border-destructive/20 bg-destructive/5 px-4 py-2.5 font-mono text-xs whitespace-pre-wrap text-destructive">{error}</pre>
      )}
      <div className="min-h-0 flex-1 overflow-auto">
        <CodeMirror theme="none" value={text} onChange={setText} extensions={extensions} basicSetup={{ foldGutter: false, highlightActiveLine: true }} height="100%" minHeight="28rem" />
      </div>
      <p className="border-t px-4 py-2 text-xs text-muted-foreground">
        Every save is validated by <code className="font-mono">mariadbd</code> first. If a restart fails, the previous file is restored automatically.
      </p>
    </div>
  );
}

export function FileEditor() {
  const { data: files, isLoading } = useQuery({ queryKey: ["config-files"], queryFn: () => api.get<ConfFile[]>("/config/files") });
  const [selected, setSelected] = useState<string | null>(null);
  const current = useMemo(() => files?.find((f) => f.path === selected) ?? files?.find((f) => f.managed) ?? files?.[0], [files, selected]);
  const { data: content } = useQuery({
    queryKey: ["config-file", current?.path],
    queryFn: () => api.get<{ content: string }>(`/config/file?path=${encodeURIComponent(current!.path)}`),
    enabled: !!current,
  });

  if (isLoading) return <Skeleton className="h-[32rem] rounded-lg" />;

  return (
    <div className="grid overflow-hidden rounded-lg border bg-card lg:grid-cols-[16rem_minmax(0,1fr)]">
      <nav className="border-b lg:border-r lg:border-b-0">
        <p className="px-4 pt-3 pb-1.5 text-[11px] font-medium tracking-wide text-muted-foreground uppercase">Option files</p>
        <ul className="pb-2">
          {files?.map((f) => (
            <li key={f.path}>
              <button
                type="button"
                onClick={() => setSelected(f.path)}
                className={cn(
                  "flex w-full items-start gap-2 px-4 py-2 text-left hover:bg-muted/50",
                  current?.path === f.path && "bg-sidebar-accent text-sidebar-accent-foreground",
                )}
              >
                {f.managed ? <FileCog className="mt-0.5 size-4 shrink-0 text-primary" /> : <FileText className="mt-0.5 size-4 shrink-0 text-muted-foreground" />}
                <span className="min-w-0">
                  <span className="block truncate font-mono text-xs">{f.path.split("/").pop()}</span>
                  <span className="block truncate text-[11px] text-muted-foreground">
                    {formatBytes(f.size)} · {timeAgo(f.modified)}
                  </span>
                </span>
              </button>
            </li>
          ))}
        </ul>
      </nav>
      {current && content ? <Editor key={`${current.path}:${content.content.length}:${current.modified}`} file={current} initial={content.content} /> : <Skeleton className="m-4 h-96" />}
    </div>
  );
}
