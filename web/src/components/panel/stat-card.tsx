import type { LucideIcon } from "lucide-react";
import { cn } from "@/lib/utils";

export function StatCard({
  label,
  value,
  hint,
  icon: Icon,
  percent,
  showBadge = true,
}: {
  label: string;
  value: React.ReactNode;
  hint?: React.ReactNode;
  icon: LucideIcon;
  /** optional 0-100 usage meter */
  percent?: number;
  /** show the % chip next to the value (off when the value already is a %) */
  showBadge?: boolean;
}) {
  const level = percent === undefined ? null : percent > 90 ? "crit" : percent > 75 ? "warn" : "ok";
  return (
    <div className="rounded-lg border bg-card p-4">
      <div className="flex items-center justify-between">
        <p className="text-xs font-medium text-muted-foreground">{label}</p>
        <Icon className="size-4 text-muted-foreground/70" />
      </div>
      <div className="mt-2 flex items-baseline gap-2">
        <p className="text-2xl font-semibold tracking-tight tabular-nums">{value}</p>
        {percent !== undefined && showBadge && (
          <span
            className={cn(
              "rounded px-1.5 py-0.5 text-[11px] font-medium tabular-nums",
              level === "crit" && "bg-destructive/10 text-destructive",
              level === "warn" && "bg-warning/15 text-amber-700 dark:text-warning",
              level === "ok" && "bg-primary/10 text-primary",
            )}
          >
            {percent.toFixed(0)}%
          </span>
        )}
      </div>
      {hint && <p className="mt-0.5 truncate text-xs text-muted-foreground">{hint}</p>}
      {percent !== undefined && (
        <div className="mt-3 h-1 overflow-hidden rounded-full bg-muted">
          <div
            className={cn(
              "h-full rounded-full transition-[width] duration-700",
              level === "crit" ? "bg-destructive" : level === "warn" ? "bg-warning" : "bg-brand",
            )}
            style={{ width: `${Math.min(100, Math.max(1, percent))}%` }}
          />
        </div>
      )}
    </div>
  );
}
