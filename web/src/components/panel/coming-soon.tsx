import type { LucideIcon } from "lucide-react";
import { Check, Sparkles } from "lucide-react";
import { PageHeader } from "./page-header";

export function ComingSoon({
  title,
  description,
  icon: Icon = Sparkles,
  features,
}: {
  title: string;
  description: string;
  icon?: LucideIcon;
  features: string[];
}) {
  return (
    <>
      <PageHeader title={title} description={description} />
      <div className="rounded-lg border bg-card">
        <div className="flex items-center gap-3 border-b px-5 py-4">
          <span className="grid size-9 place-items-center rounded-md bg-primary/10 text-primary">
            <Icon className="size-4.5" />
          </span>
          <div>
            <p className="text-sm font-medium">In development</p>
            <p className="text-xs text-muted-foreground">This module ships in an upcoming phase. Planned capabilities:</p>
          </div>
          <span className="ml-auto hidden rounded-full border border-warning/40 bg-warning/10 px-2 py-0.5 text-[11px] font-medium text-amber-700 sm:inline dark:text-warning">
            Roadmap
          </span>
        </div>
        <ul className="grid gap-x-6 gap-y-2.5 p-5 text-[13px] sm:grid-cols-2 xl:grid-cols-3">
          {features.map((f) => (
            <li key={f} className="flex items-center gap-2 text-muted-foreground">
              <Check className="size-3.5 shrink-0 text-primary" />
              {f}
            </li>
          ))}
        </ul>
      </div>
    </>
  );
}
