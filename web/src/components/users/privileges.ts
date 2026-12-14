export const DB_PRIVILEGES = [
  "SELECT", "INSERT", "UPDATE", "DELETE", "CREATE", "DROP", "INDEX", "ALTER", "CREATE TEMPORARY TABLES", "LOCK TABLES",
  "EXECUTE", "CREATE VIEW", "SHOW VIEW", "CREATE ROUTINE", "ALTER ROUTINE", "EVENT", "TRIGGER", "REFERENCES", "DELETE HISTORY",
];

export const GLOBAL_ONLY_PRIVILEGES = [
  "RELOAD", "SHUTDOWN", "PROCESS", "FILE", "SHOW DATABASES", "SUPER", "REPLICATION SLAVE", "REPLICATION CLIENT", "CREATE USER",
  "BINLOG MONITOR", "SLAVE MONITOR", "CONNECTION ADMIN", "READ_ONLY ADMIN",
];

export type PresetId = "read" | "write" | "owner" | "all" | "custom";

const READ = ["SELECT", "SHOW VIEW"];
const WRITE = ["SELECT", "INSERT", "UPDATE", "DELETE", "CREATE TEMPORARY TABLES", "LOCK TABLES", "EXECUTE", "SHOW VIEW"];
const OWNER = [...WRITE, "CREATE", "ALTER", "INDEX", "DROP", "REFERENCES", "CREATE VIEW", "TRIGGER", "CREATE ROUTINE", "ALTER ROUTINE", "EVENT"];

export const PRESETS: { id: PresetId; label: string; hint: string; privileges: string[] }[] = [
  { id: "read", label: "Read only", hint: "SELECT and SHOW VIEW", privileges: READ },
  { id: "write", label: "Read & write", hint: "Read, insert, update, delete — no schema changes", privileges: WRITE },
  { id: "owner", label: "App owner", hint: "Read/write plus schema changes (migrations)", privileges: OWNER },
  { id: "all", label: "Full access", hint: "ALL PRIVILEGES", privileges: ["ALL"] },
];

const same = (a: string[], b: string[]) => a.length === b.length && a.every((x) => b.includes(x));

export function detectPreset(privs: string[]): PresetId {
  return PRESETS.find((p) => same(p.privileges, privs))?.id ?? "custom";
}

export function presetLabel(privs: string[]): string {
  const id = detectPreset(privs);
  return id === "custom" ? privs.join(", ") : PRESETS.find((p) => p.id === id)!.label;
}

/** Hosts that only allow local connections. */
export function isLocalHost(h: string) {
  return h === "localhost" || h === "127.0.0.1" || h === "::1";
}
