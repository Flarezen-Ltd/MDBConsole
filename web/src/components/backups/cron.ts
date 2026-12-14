/** Friendly schedule builder <-> 5-field cron (server local time). */

export type Freq =
  | { type: "minutes"; every: number }
  | { type: "hourly"; minute: number }
  | { type: "daily"; hour: number; minute: number }
  | { type: "weekly"; day: number; hour: number; minute: number }
  | { type: "custom"; cron: string };

export const DAYS = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];

export function toCron(f: Freq): string {
  switch (f.type) {
    case "minutes":
      return `*/${f.every} * * * *`;
    case "hourly":
      return `${f.minute} * * * *`;
    case "daily":
      return `${f.minute} ${f.hour} * * *`;
    case "weekly":
      return `${f.minute} ${f.hour} * * ${f.day}`;
    case "custom":
      return f.cron.trim();
  }
}

const num = (s: string) => (/^\d+$/.test(s) ? Number(s) : null);

export function fromCron(cron: string): Freq {
  const p = cron.trim().split(/\s+/);
  if (p.length === 5) {
    const [m, h, dom, mon, dow] = p;
    const every = m.match(/^\*\/(\d+)$/);
    if (every && h === "*" && dom === "*" && mon === "*" && dow === "*") return { type: "minutes", every: Number(every[1]) };
    if (num(m) !== null && h === "*" && dom === "*" && mon === "*" && dow === "*") return { type: "hourly", minute: num(m)! };
    if (num(m) !== null && num(h) !== null && dom === "*" && mon === "*" && dow === "*") return { type: "daily", hour: num(h)!, minute: num(m)! };
    if (num(m) !== null && num(h) !== null && dom === "*" && mon === "*" && num(dow) !== null)
      return { type: "weekly", day: num(dow)! % 7, hour: num(h)!, minute: num(m)! };
  }
  return { type: "custom", cron };
}

const hhmm = (h: number, m: number) => `${String(h).padStart(2, "0")}:${String(m).padStart(2, "0")}`;

export function describeCron(cron: string): string {
  const f = fromCron(cron);
  switch (f.type) {
    case "minutes":
      return f.every === 1 ? "Every minute" : `Every ${f.every} minutes`;
    case "hourly":
      return `Every hour at :${String(f.minute).padStart(2, "0")}`;
    case "daily":
      return `Daily at ${hhmm(f.hour, f.minute)}`;
    case "weekly":
      return `${DAYS[f.day]}s at ${hhmm(f.hour, f.minute)}`;
    case "custom":
      return `Cron: ${f.cron}`;
  }
}
