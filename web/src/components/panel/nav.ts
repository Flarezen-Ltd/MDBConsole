import {
  Activity,
  AppWindow,
  Boxes,
  CloudUpload,
  Database,
  History,
  LayoutDashboard,
  ListChecks,
  Settings,
  Shield,
  SlidersHorizontal,
  Users,
  type LucideIcon,
} from "lucide-react";

export interface NavItem {
  href: string;
  label: string;
  icon: LucideIcon;
  /** Tailwind color classes for the icon chip */
  color: string;
}

export interface NavGroup {
  label: string;
  items: NavItem[];
}

export const NAV: NavGroup[] = [
  {
    label: "Overview",
    items: [
      { href: "/", label: "Dashboard", icon: LayoutDashboard, color: "text-violet-500 bg-violet-500/10" },
      { href: "/monitoring", label: "Monitoring", icon: Activity, color: "text-pink-500 bg-pink-500/10" },
    ],
  },
  {
    label: "Database",
    items: [
      { href: "/mariadb", label: "MariaDB Server", icon: Database, color: "text-sky-500 bg-sky-500/10" },
      { href: "/config", label: "Configuration", icon: SlidersHorizontal, color: "text-amber-500 bg-amber-500/10" },
      { href: "/databases", label: "Databases", icon: Boxes, color: "text-emerald-500 bg-emerald-500/10" },
      { href: "/users", label: "Users & Access", icon: Users, color: "text-indigo-500 bg-indigo-500/10" },
      { href: "/phpmyadmin", label: "phpMyAdmin", icon: AppWindow, color: "text-orange-500 bg-orange-500/10" },
    ],
  },
  {
    label: "Protection",
    items: [
      { href: "/backups", label: "Backups", icon: CloudUpload, color: "text-cyan-500 bg-cyan-500/10" },
      { href: "/restore", label: "Restore", icon: History, color: "text-fuchsia-500 bg-fuchsia-500/10" },
      { href: "/firewall", label: "Firewall", icon: Shield, color: "text-rose-500 bg-rose-500/10" },
    ],
  },
  {
    label: "System",
    items: [
      { href: "/jobs", label: "Jobs & Logs", icon: ListChecks, color: "text-teal-500 bg-teal-500/10" },
      { href: "/settings", label: "Settings", icon: Settings, color: "text-slate-500 bg-slate-500/10" },
    ],
  },
];

export const ALL_NAV_ITEMS = NAV.flatMap((g) => g.items);

export function isActive(pathname: string, href: string) {
  const p = pathname.replace(/\/$/, "") || "/";
  return href === "/" ? p === "/" : p === href || p.startsWith(`${href}/`);
}
