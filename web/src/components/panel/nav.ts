import {
  Activity,
  Bell,
  AppWindow,
  Boxes,
  CloudUpload,
  Database,
  History,
  LayoutDashboard,
  Network,
  GitFork,
  ListChecks,
  ScrollText,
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
}

export interface NavGroup {
  label: string;
  items: NavItem[];
}

export const NAV: NavGroup[] = [
  {
    label: "Overview",
    items: [
      { href: "/", label: "Dashboard", icon: LayoutDashboard },
      { href: "/monitoring", label: "Monitoring", icon: Activity },
    ],
  },
  {
    label: "Database",
    items: [
      { href: "/mariadb", label: "MariaDB Server", icon: Database },
      { href: "/config", label: "Configuration", icon: SlidersHorizontal },
      { href: "/databases", label: "Databases", icon: Boxes },
      { href: "/users", label: "Users & Access", icon: Users },
      { href: "/replication", label: "Replication", icon: GitFork },
      { href: "/galera", label: "Galera Cluster", icon: Network },
      { href: "/phpmyadmin", label: "phpMyAdmin", icon: AppWindow },
    ],
  },
  {
    label: "Protection",
    items: [
      { href: "/backups", label: "Backups", icon: CloudUpload },
      { href: "/restore", label: "Restore", icon: History },
      { href: "/firewall", label: "Firewall", icon: Shield },
    ],
  },
  {
    label: "System",
    items: [
      { href: "/alerts", label: "Alerts", icon: Bell },
      { href: "/jobs", label: "Jobs & Logs", icon: ListChecks },
      { href: "/audit", label: "Audit log", icon: ScrollText },
      { href: "/settings", label: "Settings", icon: Settings },
    ],
  },
];

export const ALL_NAV_ITEMS = NAV.flatMap((g) => g.items);

export function isActive(pathname: string, href: string) {
  const p = pathname.replace(/\/$/, "") || "/";
  return href === "/" ? p === "/" : p === href || p.startsWith(`${href}/`);
}
