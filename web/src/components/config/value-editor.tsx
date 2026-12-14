"use client";

import type { VarInfo } from "@/lib/types";
import { formatBytes } from "@/lib/format";
import { cn } from "@/lib/utils";
import { Input } from "@/components/ui/input";

const SUFFIX: Record<string, number> = { K: 2 ** 10, M: 2 ** 20, G: 2 ** 30, T: 2 ** 40 };

export function parseSize(v: string): number | null {
  const m = v.trim().match(/^(-?\d+)\s*([kmgtKMGT])?$/);
  if (!m) return null;
  return Number(m[1]) * (m[2] ? SUFFIX[m[2].toUpperCase()] : 1);
}

/** Heuristic: integer variables that hold a byte size. */
export function isBytes(v: VarInfo) {
  return v.vtype.includes("INT") && /(_size|buffer|packet|_heap_table|_mem|cache_size|max_binlog|log_file)/.test(v.name) && !/(instances|_count|_cells|_pages|_chunk_size$)/.test(v.name);
}

export function displayValue(v: VarInfo, raw: string | null): string {
  if (raw == null) return "NULL";
  if (raw === "") return '""';
  if (isBytes(v)) {
    const n = parseSize(raw);
    if (n != null && n >= 1024) return formatBytes(n, n % 2 ** 20 === 0 ? 0 : 1);
  }
  return raw;
}

function Segmented({ value, options, onChange }: { value: string; options: string[]; onChange: (v: string) => void }) {
  return (
    <div role="radiogroup" className="inline-flex rounded-md border bg-background p-0.5">
      {options.map((o) => (
        <button
          key={o}
          type="button"
          role="radio"
          aria-checked={value.toUpperCase() === o}
          onClick={() => onChange(o)}
          className={cn(
            "rounded px-3 py-1 text-xs font-medium",
            value.toUpperCase() === o ? "bg-primary text-primary-foreground" : "text-muted-foreground hover:text-foreground",
          )}
        >
          {o}
        </button>
      ))}
    </div>
  );
}

/** Type-aware input for one variable. */
export function ValueEditor({ v, value, onChange }: { v: VarInfo; value: string; onChange: (v: string) => void }) {
  if (v.vtype === "BOOLEAN") {
    return <Segmented value={value} options={["ON", "OFF"]} onChange={onChange} />;
  }
  if (v.vtype === "ENUM" && v.options) {
    return (
      <select
        value={v.options.find((o) => o.toLowerCase() === value.toLowerCase()) ?? value}
        onChange={(e) => onChange(e.target.value)}
        className="h-8 rounded-md border bg-background px-2 text-[13px] focus-visible:ring-2 focus-visible:ring-ring/40 focus-visible:outline-none"
      >
        {v.options.map((o) => (
          <option key={o} value={o}>
            {o}
          </option>
        ))}
      </select>
    );
  }
  if (v.vtype === "SET" && v.options) {
    const selected = new Set(value.split(",").map((s) => s.trim().toUpperCase()).filter(Boolean));
    const toggle = (o: string) => {
      const next = new Set(selected);
      if (next.has(o.toUpperCase())) next.delete(o.toUpperCase());
      else next.add(o.toUpperCase());
      onChange(v.options!.filter((x) => next.has(x.toUpperCase())).join(","));
    };
    return (
      <div className="flex max-w-2xl flex-wrap gap-1.5">
        {v.options.map((o) => (
          <button
            key={o}
            type="button"
            onClick={() => toggle(o)}
            className={cn(
              "rounded border px-1.5 py-0.5 font-mono text-[11px]",
              selected.has(o.toUpperCase()) ? "border-primary bg-primary/10 text-primary" : "text-muted-foreground hover:text-foreground",
            )}
          >
            {o}
          </button>
        ))}
      </div>
    );
  }
  const numeric = v.vtype.includes("INT") || v.vtype === "DOUBLE";
  const bytes = isBytes(v) ? parseSize(value) : null;
  return (
    <div className="flex flex-wrap items-center gap-2">
      <Input
        value={value}
        onChange={(e) => onChange(e.target.value)}
        className="h-8 w-64 font-mono text-[13px]"
        inputMode={numeric ? "decimal" : "text"}
        spellCheck={false}
        autoFocus
      />
      {bytes != null && bytes >= 1024 && <span className="text-xs text-muted-foreground">= {formatBytes(bytes, 1)}</span>}
      {numeric && (v.min || v.max) && (
        <span className="text-xs text-muted-foreground">
          range {v.min ?? "–"} … {v.max ?? "–"}
          {v.vtype.includes("INT") && " · K/M/G suffix allowed"}
        </span>
      )}
    </div>
  );
}
