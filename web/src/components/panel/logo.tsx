import Link from "next/link";
import { cn } from "@/lib/utils";

/** Stacked-disk database mark on the brand gradient. */
export function LogoMark({ className }: { className?: string }) {
  return (
    <span className={cn("grid size-7 place-items-center rounded-md bg-brand text-white shadow-sm", className)}>
      <svg viewBox="0 0 24 24" fill="none" className="size-4" aria-hidden>
        <ellipse cx="12" cy="6" rx="7" ry="2.6" stroke="currentColor" strokeWidth="2" />
        <path d="M5 6v6c0 1.4 3.1 2.6 7 2.6s7-1.2 7-2.6V6" stroke="currentColor" strokeWidth="2" />
        <path d="M5 12v6c0 1.4 3.1 2.6 7 2.6s7-1.2 7-2.6v-6" stroke="currentColor" strokeWidth="2" />
      </svg>
    </span>
  );
}

export function Logo({ href = "/" }: { href?: string }) {
  return (
    <Link href={href} className="flex items-center gap-2.5">
      <LogoMark />
      <span className="text-sm font-semibold tracking-tight">
        DB Server <span className="text-muted-foreground font-normal">Manager</span>
      </span>
    </Link>
  );
}
