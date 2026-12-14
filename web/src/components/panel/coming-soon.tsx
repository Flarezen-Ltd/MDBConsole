import type { LucideIcon } from "lucide-react";
import { Sparkles } from "lucide-react";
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
      <div className="relative overflow-hidden rounded-2xl border bg-card p-8 sm:p-12">
        <div className="absolute inset-0 bg-grid opacity-60" />
        <div className="relative mx-auto max-w-lg text-center">
          <span className="mx-auto mb-5 grid size-14 place-items-center rounded-2xl bg-brand-gradient text-white shadow-lg shadow-primary/30">
            <Icon className="size-6" />
          </span>
          <h3 className="text-lg font-semibold">Coming in an upcoming phase</h3>
          <p className="mt-1 text-sm text-muted-foreground">This module is on the roadmap. Here is what it will include:</p>
          <ul className="mt-6 grid gap-2 text-left text-sm sm:grid-cols-2">
            {features.map((f) => (
              <li key={f} className="flex items-start gap-2 rounded-lg bg-muted/60 px-3 py-2">
                <span className="mt-1.5 size-1.5 shrink-0 rounded-full bg-primary" />
                {f}
              </li>
            ))}
          </ul>
        </div>
      </div>
    </>
  );
}
