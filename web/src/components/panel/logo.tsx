import Link from "next/link";
import { cn } from "@/lib/utils";

/** The MDBConsole app icon. */
export function LogoMark({ className }: { className?: string }) {
  return (
    // eslint-disable-next-line @next/next/no-img-element
    <img src="/logo/mark.png" alt="MDBConsole" className={cn("size-7 rounded-[22%] shadow-sm", className)} draggable={false} />
  );
}

/**
 * Icon + "MDBConsole" wordmark. The artwork comes in two colourways: dark lettering for light
 * backgrounds and white lettering for dark ones. `on="dark"` forces the white one (e.g. the login
 * brand panel); by default it follows the theme.
 */
export function Wordmark({ className, on }: { className?: string; on?: "dark" }) {
  const cls = cn("h-7 w-auto", className);
  if (on === "dark") {
    // eslint-disable-next-line @next/next/no-img-element
    return <img src="/logo/wordmark-dark.webp" alt="MDBConsole" className={cls} draggable={false} />;
  }
  return (
    <>
      {/* eslint-disable-next-line @next/next/no-img-element */}
      <img src="/logo/wordmark-light.webp" alt="MDBConsole" className={cn(cls, "dark:hidden")} draggable={false} />
      {/* eslint-disable-next-line @next/next/no-img-element */}
      <img src="/logo/wordmark-dark.webp" alt="" aria-hidden className={cn(cls, "hidden dark:block")} draggable={false} />
    </>
  );
}

export function Logo({ href = "/" }: { href?: string }) {
  return (
    <Link href={href} className="flex items-center" aria-label="MDBConsole home">
      <Wordmark />
    </Link>
  );
}
