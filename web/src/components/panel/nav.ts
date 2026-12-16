import {
  Activity,
  Bell,
  AppWindow,
  Boxes,
  CloudUpload,
  Database,
  History,
  Import,
  LayoutDashboard,
  Network,
  GitFork,
  ListChecks,
  ScrollText,
  Settings,
  Shield,
  SlidersHorizontal,
  UserCog,
  Users,
  type LucideIcon,
} from "lucide-react";

export interface NavItem {
  href: string;
  label: string;
  icon: LucideIcon;
  /** Permission(s) needed to see the page (any one of them). Omitted = every signed-in user. */
  perm?: string[];
}

export interface NavGroup {
  label: string;
  items: NavItem[];
}

export const NAV: NavGroup[] = [
  {
    label: "Overview",
    items: [
      { href: "/", label: "Dashboard", icon: LayoutDashboard, perm: ["monitoring.view"] },
      { href: "/monitoring", label: "Monitoring", icon: Activity, perm: ["monitoring.view"] },
    ],
  },
  {
    label: "Database",
    items: [
      { href: "/mariadb", label: "MariaDB Server", icon: Database, perm: ["mariadb.view"] },
      { href: "/config", label: "Configuration", icon: SlidersHorizontal, perm: ["config.view"] },
      { href: "/databases", label: "Databases", icon: Boxes, perm: ["databases.view"] },
      { href: "/users", label: "Users & Access", icon: Users, perm: ["dbusers.view"] },
      { href: "/replication", label: "Replication", icon: GitFork, perm: ["cluster.view"] },
      { href: "/galera", label: "Galera Cluster", icon: Network, perm: ["cluster.view"] },
      { href: "/import", label: "Import & migrate", icon: Import, perm: ["import.run"] },
      { href: "/phpmyadmin", label: "phpMyAdmin", icon: AppWindow, perm: ["phpmyadmin.use", "phpmyadmin.manage"] },
    ],
  },
  {
    label: "Protection",
    items: [
      { href: "/backups", label: "Backups", icon: CloudUpload, perm: ["backups.view"] },
      { href: "/restore", label: "Restore", icon: History, perm: ["restore.run"] },
      { href: "/firewall", label: "Firewall", icon: Shield, perm: ["firewall.view"] },
    ],
  },
  {
    label: "System",
    items: [
      { href: "/alerts", label: "Alerts", icon: Bell, perm: ["alerts.view"] },
      { href: "/jobs", label: "Jobs & Logs", icon: ListChecks, perm: ["jobs.view"] },
      { href: "/audit", label: "Audit log", icon: ScrollText, perm: ["audit.view"] },
      { href: "/team", label: "Team & roles", icon: UserCog, perm: ["users.manage"] },
      { href: "/settings", label: "Settings", icon: Settings },
    ],
  },
];

export const ALL_NAV_ITEMS = NAV.flatMap((g) => g.items);

export function isActive(pathname: string, href: string) {
  const p = pathname.replace(/\/$/, "") || "/";
  return href === "/" ? p === "/" : p === href || p.startsWith(`${href}/`);
}
