"use client";

import Link from "next/link";
import { usePathname, useRouter } from "next/navigation";
import { useEffect, useState, useSyncExternalStore } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useTheme } from "next-themes";
import { ChevronRight, LogOut, Menu, Monitor, Moon, Settings, Sun, UserRound } from "lucide-react";
import { cn } from "@/lib/utils";
import { api } from "@/lib/api";
import type { Me, SystemInfo } from "@/lib/types";
import { useMe } from "@/hooks/use-me";
import { AccountGate, NoAccess } from "./account-gate";
import { UpdateNotices } from "./update-notices";
import { NAV, isActive } from "./nav";
import { Logo } from "./logo";
import { UserAvatar } from "./user-avatar";
import { Button } from "@/components/ui/button";
import { Sheet, SheetContent, SheetTitle } from "@/components/ui/sheet";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuGroup,
  DropdownMenuItem,
  DropdownMenuLabel,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";

function SidebarNav({ onNavigate }: { onNavigate?: () => void }) {
  const pathname = usePathname();
  const { can } = useMe();
  // Only what this role may open; empty groups disappear.
  const groups = NAV.map((g) => ({ ...g, items: g.items.filter((i) => can(i.perm)) })).filter((g) => g.items.length > 0);
  return (
    <nav className="flex-1 space-y-5 overflow-y-auto px-3 py-4">
      {groups.map((group) => (
        <div key={group.label}>
          <p className="mb-1.5 px-2.5 text-[11px] font-medium tracking-wide text-muted-foreground/70 uppercase">
            {group.label}
          </p>
          <ul className="space-y-px">
            {group.items.map(({ href, label, icon: Icon }) => {
              const active = isActive(pathname, href);
              return (
                <li key={href}>
                  <Link
                    href={href}
                    onClick={onNavigate}
                    className={cn(
                      "relative flex h-8 items-center gap-2.5 rounded-md px-2.5 text-[13px] transition-colors",
                      active
                        ? "bg-sidebar-accent font-medium text-sidebar-accent-foreground"
                        : "text-sidebar-foreground/75 hover:bg-muted hover:text-sidebar-foreground",
                    )}
                  >
                    {active && <span className="absolute top-1.5 bottom-1.5 -left-3 w-[3px] rounded-r bg-brand" />}
                    <Icon className={cn("size-4 shrink-0", active ? "text-primary" : "text-muted-foreground")} />
                    {label}
                  </Link>
                </li>
              );
            })}
          </ul>
        </div>
      ))}
    </nav>
  );
}

function ServerFooter() {
  const { can } = useMe();
  const { data: sys } = useQuery({
    queryKey: ["system-info"],
    queryFn: () => api.get<SystemInfo>("/system/info"),
    refetchInterval: 10_000,
    enabled: can("monitoring.view"),
  });
  return (
    <div className="border-t p-3">
      <div className="flex items-center gap-2.5 rounded-md bg-muted/60 px-2.5 py-2">
        <span className="relative flex size-2">
          <span className="absolute inline-flex size-full animate-ping rounded-full bg-success opacity-50" />
          <span className="relative inline-flex size-2 rounded-full bg-success" />
        </span>
        <div className="min-w-0 leading-tight">
          <p className="truncate text-xs font-medium">{sys?.hostname ?? "Connecting…"}</p>
          <p className="truncate text-[11px] text-muted-foreground">{sys ? sys.os.pretty_name : "—"}</p>
        </div>
      </div>
    </div>
  );
}

function SidebarContents({ onNavigate }: { onNavigate?: () => void }) {
  return (
    <>
      <div className="flex h-14 items-center border-b px-4">
        <Logo />
      </div>
      <SidebarNav onNavigate={onNavigate} />
      <ServerFooter />
    </>
  );
}

function ThemeToggle() {
  const { theme, setTheme } = useTheme();
  // false during static prerender, true in the browser (avoids hydration mismatch)
  const mounted = useSyncExternalStore(
    () => () => {},
    () => true,
    () => false,
  );
  const next = theme === "light" ? "dark" : theme === "dark" ? "system" : "light";
  const Icon = !mounted ? Monitor : theme === "light" ? Sun : theme === "dark" ? Moon : Monitor;
  return (
    <Button
      variant="ghost"
      size="icon-sm"
      aria-label={mounted ? `Switch to ${next} theme` : "Toggle theme"}
      title={mounted ? `Theme: ${theme}` : undefined}
      onClick={() => setTheme(next)}
    >
      <Icon />
    </Button>
  );
}

function UserMenu({ me }: { me?: Me }) {
  const router = useRouter();
  const qc = useQueryClient();
  async function logout() {
    await api.post("/auth/logout").catch(() => {});
    qc.clear();
    router.replace("/login");
  }
  // The name once the person has set one, otherwise their email.
  const shown = me?.full_name || me?.email || me?.username || "";
  return (
    <DropdownMenu>
      <DropdownMenuTrigger
        render={
          <Button variant="ghost" size="sm" className="gap-2 pr-2 pl-1">
            <UserAvatar id={me?.id ?? 0} version={me?.avatar_version ?? 0} name={shown} />
            <span className="hidden max-w-56 truncate text-[13px] sm:inline">{shown || "…"}</span>
          </Button>
        }
      />
      <DropdownMenuContent align="end" className="w-64">
        <DropdownMenuGroup>
          <DropdownMenuLabel className="flex items-center gap-2.5 py-2">
            <UserAvatar id={me?.id ?? 0} version={me?.avatar_version ?? 0} name={shown} className="size-9 text-sm" />
            <span className="min-w-0">
              <span className="block truncate text-[13px] font-medium text-foreground">{me?.full_name || me?.email}</span>
              {me?.full_name && <span className="block truncate text-xs font-normal text-muted-foreground">{me.email}</span>}
              {me?.role && <span className="block text-[11px] font-normal text-muted-foreground">{me.role}</span>}
            </span>
          </DropdownMenuLabel>
        </DropdownMenuGroup>
        <DropdownMenuSeparator />
        <DropdownMenuItem onClick={() => router.push("/profile")}>
          <UserRound /> Your profile
        </DropdownMenuItem>
        <DropdownMenuItem onClick={() => router.push("/settings")}>
          <Settings /> Account settings
        </DropdownMenuItem>
        <DropdownMenuItem variant="destructive" onClick={logout}>
          <LogOut /> Sign out
        </DropdownMenuItem>
      </DropdownMenuContent>
    </DropdownMenu>
  );
}

export function PanelShell({ children }: { children: React.ReactNode }) {
  const pathname = usePathname();
  const [mobileOpen, setMobileOpen] = useState(false);
  const router = useRouter();
  const { me, can, isError } = useMe();
  const group = NAV.find((g) => g.items.some((i) => isActive(pathname, i.href)));
  const current = group?.items.find((i) => isActive(pathname, i.href));
  const account = pathname.startsWith("/profile") ? "Your profile" : undefined;
  const gated = !!me && (me.must_change_password || me.email_required || me.two_factor_required);
  const allowed = !current || can(current.perm);

  // A role without the dashboard lands on the first page it can open instead.
  const home = me ? NAV.flatMap((g) => g.items).find((i) => can(i.perm)) : undefined;
  useEffect(() => {
    if (me && !gated && !allowed && pathname === "/" && home) router.replace(home.href);
  }, [me, gated, allowed, pathname, home, router]);

  if (isError) return null; // api() already redirected to /login

  return (
    <div className="min-h-dvh bg-background">
      <aside className="fixed inset-y-0 left-0 z-30 hidden w-60 flex-col border-r bg-sidebar lg:flex">
        <SidebarContents />
      </aside>

      <Sheet open={mobileOpen} onOpenChange={setMobileOpen}>
        <SheetContent side="left" className="flex w-64 flex-col gap-0 bg-sidebar p-0" showCloseButton={false}>
          <SheetTitle className="sr-only">Navigation</SheetTitle>
          <SidebarContents onNavigate={() => setMobileOpen(false)} />
        </SheetContent>
      </Sheet>

      <div className="lg:pl-60">
        <header className="sticky top-0 z-20 flex h-14 items-center gap-2 border-b bg-background/85 px-4 backdrop-blur-md sm:px-6">
          <Button variant="ghost" size="icon-sm" className="-ml-1 lg:hidden" aria-label="Open menu" onClick={() => setMobileOpen(true)}>
            <Menu />
          </Button>
          <nav className="flex min-w-0 items-center gap-1.5 text-[13px]">
            <span className="hidden text-muted-foreground sm:inline">{account ? "Account" : (group?.label ?? "Panel")}</span>
            <ChevronRight className="hidden size-3.5 text-muted-foreground/60 sm:inline" />
            <span className="truncate font-medium">{account ?? current?.label ?? ""}</span>
          </nav>
          <div className="ml-auto flex items-center gap-1">
            <ThemeToggle />
            <div className="mx-1 h-5 w-px bg-border" />
            <UserMenu me={me} />
          </div>
        </header>
        <main className="px-4 py-5 sm:px-6 lg:px-8 lg:py-6">
          {!me ? null : gated ? <AccountGate me={me} /> : allowed ? (
            <>
              <UpdateNotices />
              {children}
            </>
          ) : <NoAccess role={me.role} />}
        </main>
      </div>
    </div>
  );
}
