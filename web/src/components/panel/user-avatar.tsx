import { cn } from "@/lib/utils";

/** A person's photo, or their initial when they have none. */
export function UserAvatar({
  id,
  version,
  name,
  className,
}: {
  id: number;
  /** `avatar_version` from the API (0 = no photo). */
  version: number;
  /** Anything to take the initial from: name, else email. */
  name: string;
  className?: string;
}) {
  if (version > 0) {
    return (
      // eslint-disable-next-line @next/next/no-img-element
      <img src={`/api/auth/avatar/${id}?v=${version}`} alt="" draggable={false} className={cn("size-6 shrink-0 rounded-full object-cover", className)} />
    );
  }
  return (
    <span className={cn("grid size-6 shrink-0 place-items-center rounded-full bg-primary/12 text-[11px] font-semibold text-primary", className)} aria-hidden>
      {name.trim()[0]?.toUpperCase() ?? "·"}
    </span>
  );
}
