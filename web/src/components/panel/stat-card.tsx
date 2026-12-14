import type { LucideIcon } from "lucide-react";
import { cn } from "@/lib/utils";

const TONES = {
  violet: "from-violet-500/15 to-violet-500/0 text-violet-600 dark:text-violet-400",
  sky: "from-sky-500/15 to-sky-500/0 text-sky-600 dark:text-sky-400",
  emerald: "from-emerald-500/15 to-emerald-500/0 text-emerald-600 dark:text-emerald-400",
  amber: "from-amber-500/15 to-amber-500/0 text-amber-600 dark:text-amber-400",
  pink: "from-pink-500/15 to-pink-500/0 text-pink-600 dark:text-pink-400",
  cyan: "from-cyan-500/15 to-cyan-500/0 text-cyan-600 dark:text-cyan-400",
} as const;

export type Tone = keyof typeof TONES;

export function StatCard({
  label,
  value,
  hint,
  icon: Icon,
  tone = "violet",
  percent,
}: {
  label: string;
  value: React.ReactNode;
  hint?: React.ReactNode;
  icon: LucideIcon;
  tone?: Tone;
  /** optional 0-100 usage bar */
  percent?: number;
}) {
  return (
    <div className="relative overflow-hidden rounded-2xl border bg-card p-5 shadow-sm transition-shadow hover:shadow-md">
      <div className={cn("pointer-events-none absolute inset-0 bg-gradient-to-br", TONES[tone])} />
      <div className="relative flex items-start justify-between gap-3">
        <div className="min-w-0 space-y-1">
          <p className="text-xs font-medium tracking-wide text-muted-foreground uppercase">{label}</p>
          <p className="truncate text-2xl font-bold tracking-tight text-foreground">{value}</p>
          {hint && <p className="truncate text-xs text-muted-foreground">{hint}</p>}
        </div>
        <span className={cn("grid size-10 shrink-0 place-items-center rounded-xl bg-background/70 shadow-sm", TONES[tone].split(" ").slice(2).join(" "))}>
          <Icon className="size-5" />
        </span>
      </div>
      {percent !== undefined && (
        <div className="relative mt-4 h-1.5 overflow-hidden rounded-full bg-muted">
          <div
            className={cn(
              "h-full rounded-full transition-all",
              percent > 90 ? "bg-destructive" : percent > 75 ? "bg-warning" : "bg-brand-gradient",
            )}
            style={{ width: `${Math.min(100, Math.max(0, percent))}%` }}
          />
        </div>
      )}
    </div>
  );
}
