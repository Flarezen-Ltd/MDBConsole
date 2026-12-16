"use client";

import { useState } from "react";
import { useMutation } from "@tanstack/react-query";
import { toast } from "sonner";
import { Loader2, PlugZap } from "lucide-react";
import { api, ApiError } from "@/lib/api";
import { formatBytes } from "@/lib/format";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { NativeSelect } from "@/components/ui/native-select";
import { Switch } from "@/components/ui/switch";
import { Field, Note } from "./shared";
import type { ImportOverview, RemoteScan } from "./types";

function Toggle({ checked, onChange, children, hint }: { checked: boolean; onChange: (v: boolean) => void; children: React.ReactNode; hint?: string }) {
  return (
    <label className="flex items-start gap-2 text-[13px]">
      <Switch size="sm" checked={checked} onCheckedChange={onChange} className="mt-0.5" />
      <span>
        {children}
        {hint && <span className="block text-xs text-muted-foreground">{hint}</span>}
      </span>
    </label>
  );
}

interface Sel {
  on: boolean;
  target: string;
  if_exists: "fail" | "replace";
}

export function RemoteImport({ overview, onStarted }: { overview: ImportOverview; onStarted: (importId: string, jobId: string) => void }) {
  const [host, setHost] = useState("");
  const [port, setPort] = useState("3306");
  const [user, setUser] = useState("");
  const [password, setPassword] = useState("");
  const [tls, setTls] = useState("encrypted");
  const [ca, setCa] = useState("");
  const [scan, setScan] = useState<RemoteScan | null>(null);
  const [sel, setSel] = useState<Record<string, Sel>>({});
  const [users, setUsers] = useState<Record<string, boolean>>({});
  const [verify, setVerify] = useState(true);
  const [fixCollations, setFixCollations] = useState(true);
  const [definer, setDefiner] = useState("auto");
  const [continueOnError, setContinueOnError] = useState(false);
  const [batchCommit, setBatchCommit] = useState(true);
  const [writeBinlog, setWriteBinlog] = useState(true);
  const [confirm, setConfirm] = useState("");

  const conn = () => ({ host: host.trim(), port: Number(port) || 3306, user: user.trim(), password, tls, ca: tls === "verify" && ca.trim() ? ca : null });

  const doScan = useMutation({
    mutationFn: () => api.post<RemoteScan>("/imports/remote/scan", { conn: conn() }),
    onSuccess: (s) => {
      setScan(s);
      setSel(Object.fromEntries(s.databases.map((d) => [d.name, { on: true, target: d.name, if_exists: "fail" as const }])));
      setUsers(Object.fromEntries(s.users.filter((u) => u.portable && `${u.user}@${u.host}` !== s.server.current_user).map((u) => [`${u.user}@${u.host}`, false])));
    },
    onError: (e) => {
      setScan(null);
      toast.error(e instanceof ApiError ? e.message : "Could not connect");
    },
  });

  const start = useMutation({
    mutationFn: () =>
      api.post<{ import_id: string; job_id: string }>("/imports/remote/start", {
        conn: conn(),
        databases: Object.entries(sel)
          .filter(([, s]) => s.on)
          .map(([source, s]) => ({ source, target: s.target.trim(), if_exists: s.if_exists })),
        users: Object.entries(users).filter(([, v]) => v).map(([k]) => k),
        verify,
        fix_collations: fixCollations,
        definer,
        continue_on_error: continueOnError,
        batch_commit: batchCommit,
        write_binlog: writeBinlog,
        confirm,
      }),
    onSuccess: (r) => {
      setPassword("");
      onStarted(r.import_id, r.job_id);
    },
    onError: (e) => toast.error(e instanceof ApiError ? e.message : "Could not start the migration"),
  });

  const chosen = Object.values(sel).filter((s) => s.on);
  const valid = chosen.length > 0 && chosen.every((s) => s.target.trim());
  const canScan = host.trim() && user.trim() && password && !doScan.isPending;
  const total = scan ? scan.databases.filter((d) => sel[d.name]?.on).reduce((a, d) => a + d.bytes, 0) : 0;

  return (
    <div className="space-y-5">
      <div className="space-y-4 rounded-lg border p-4">
        <div className="flex items-center gap-2 text-sm font-medium">
          <PlugZap className="size-4" /> 1. Connect to the source server
        </div>
        <div className="grid gap-3 sm:grid-cols-[1fr_120px]">
          <Field label="Host">
            <Input value={host} onChange={(e) => setHost(e.target.value)} placeholder="db.example.com" autoComplete="off" />
          </Field>
          <Field label="Port">
            <Input value={port} onChange={(e) => setPort(e.target.value)} inputMode="numeric" />
          </Field>
          <Field label="User">
            <Input value={user} onChange={(e) => setUser(e.target.value)} autoComplete="off" />
          </Field>
          <Field label="Password">
            <Input type="password" value={password} onChange={(e) => setPassword(e.target.value)} autoComplete="new-password" />
          </Field>
        </div>
        <Field label="Connection security">
          <NativeSelect value={tls} onChange={(e) => setTls(e.target.value)}>
            <option value="encrypted">Encrypted (certificate not checked)</option>
            <option value="verify">Encrypted and verified (needs the CA certificate)</option>
            <option value="off">No encryption (only on a private network)</option>
          </NativeSelect>
        </Field>
        {tls === "verify" && (
          <Field label="CA certificate (PEM)" hint="Leave empty to use this server's trusted CAs.">
            <textarea value={ca} onChange={(e) => setCa(e.target.value)} rows={4} className="w-full rounded-md border bg-transparent p-2 font-mono text-xs" placeholder="-----BEGIN CERTIFICATE-----" />
          </Field>
        )}
        <Note>
          The source must accept connections from this server{overview.this_server_ip ? ` (${overview.this_server_ip})` : ""}. Use an account that can read everything you want, for example SELECT, SHOW VIEW, TRIGGER, EVENT, LOCK TABLES,
          PROCESS and RELOAD. The password is used for this session only and is never stored. The source is only read, never changed.
        </Note>
        <Button disabled={!canScan} onClick={() => doScan.mutate()}>
          {doScan.isPending && <Loader2 className="size-4 animate-spin" />} Connect &amp; scan
        </Button>
      </div>

      {scan && (
        <>
          <div className="space-y-3 rounded-lg border p-4">
            <div className="text-sm font-medium">2. What was found</div>
            <p className="text-[13px] text-muted-foreground">
              {scan.server.flavor} {scan.server.version} · {scan.databases.length} database(s) · {formatBytes(scan.total_bytes)} · connected as {scan.server.current_user}
            </p>
            {!scan.privileges_ok && <Note level="error">This account may not be allowed to read everything. Some data could be missing; give it SELECT, SHOW VIEW, TRIGGER, EVENT and LOCK TABLES.</Note>}
            {scan.findings.map((f, i) => (
              <Note key={i} level={f.level}>{f.text}</Note>
            ))}
          </div>

          <div className="space-y-3 rounded-lg border p-4">
            <div className="text-sm font-medium">3. Databases to copy</div>
            <div className="overflow-x-auto">
              <table className="w-full text-left text-[13px]">
                <thead className="text-xs text-muted-foreground">
                  <tr>
                    <th className="w-8 py-1" />
                    <th className="pr-3 font-medium">Source</th>
                    <th className="pr-3 font-medium">Contents</th>
                    <th className="pr-3 font-medium">Name here</th>
                    <th className="font-medium">If it exists</th>
                  </tr>
                </thead>
                <tbody>
                  {scan.databases.map((d) => {
                    const s = sel[d.name];
                    if (!s) return null;
                    const odd = Object.keys(d.engines).filter((e) => e !== "InnoDB");
                    return (
                      <tr key={d.name} className="border-t align-top">
                        <td className="py-2">
                          <input type="checkbox" checked={s.on} onChange={(e) => setSel({ ...sel, [d.name]: { ...s, on: e.target.checked } })} aria-label={`Copy ${d.name}`} />
                        </td>
                        <td className="py-2 pr-3 font-mono">{d.name}</td>
                        <td className="py-2 pr-3 text-xs text-muted-foreground">
                          {d.tables} tables, ~{d.rows.toLocaleString()} rows, {formatBytes(d.bytes)}
                          {d.views + d.routines + d.triggers + d.events > 0 && ` · ${d.views} views, ${d.routines} routines, ${d.triggers} triggers, ${d.events} events`}
                          {odd.length > 0 && <span className="text-amber-700 dark:text-amber-400"> · {odd.join(", ")}</span>}
                        </td>
                        <td className="py-1.5 pr-3">
                          <Input value={s.target} onChange={(e) => setSel({ ...sel, [d.name]: { ...s, target: e.target.value } })} disabled={!s.on} className="h-8 w-44" />
                        </td>
                        <td className="py-1.5">
                          <NativeSelect value={s.if_exists} disabled={!s.on} onChange={(e) => setSel({ ...sel, [d.name]: { ...s, if_exists: e.target.value as "fail" | "replace" } })}>
                            <option value="fail">Stop</option>
                            <option value="replace">Replace</option>
                          </NativeSelect>
                        </td>
                      </tr>
                    );
                  })}
                </tbody>
              </table>
            </div>
            <p className="text-xs text-muted-foreground">Selected: {chosen.length} database(s), about {formatBytes(total)}.</p>
          </div>

          {scan.users.length > 0 && (
            <div className="space-y-2 rounded-lg border p-4">
              <div className="text-sm font-medium">4. Accounts (optional)</div>
              <p className="text-xs text-muted-foreground">
                Only privileges on the databases you copy are carried over. Accounts using <code>caching_sha2_password</code> cannot keep their password (MariaDB cannot read that hash); they are created locked and you set a new password.
              </p>
              {scan.users.map((u) => {
                const key = `${u.user}@${u.host}`;
                const self = key === scan.server.current_user;
                return (
                  <label key={key} className="flex items-center gap-2 text-[13px]">
                    <input type="checkbox" disabled={self} checked={!!users[key]} onChange={(e) => setUsers({ ...users, [key]: e.target.checked })} />
                    <span className="font-mono">{key}</span>
                    <span className="text-xs text-muted-foreground">
                      {self ? "the account used to connect — not copied" : u.portable ? `${u.plugin} · password kept` : `${u.plugin} · created locked`}
                    </span>
                  </label>
                );
              })}
            </div>
          )}

          <div className="space-y-3 rounded-lg border p-4">
            <div className="text-sm font-medium">5. Options</div>
            <Toggle checked={verify} onChange={setVerify} hint="Counts rows in every table on both sides afterwards.">Verify row counts</Toggle>
            <Toggle checked={fixCollations} onChange={setFixCollations} hint="utf8mb4_0900_* does not exist in MariaDB.">Convert MySQL 8 collations</Toggle>
            <Field label="Views, routines and triggers owner (DEFINER)">
              <NativeSelect value={definer} onChange={(e) => setDefiner(e.target.value)}>
                <option value="auto">Keep owners that exist here, replace the others (recommended)</option>
                <option value="strip">Remove the owner</option>
                <option value="keep">Keep as on the source (fails if the account is missing)</option>
              </NativeSelect>
            </Field>
            <Toggle checked={batchCommit} onChange={setBatchCommit} hint="Much faster, especially on Galera.">Group inserts into large transactions</Toggle>
            <Toggle checked={writeBinlog} onChange={setWriteBinlog} hint="Turn off only if replicas should not receive this data.">Write to the binary log (replicate to other nodes)</Toggle>
            <Toggle checked={continueOnError} onChange={setContinueOnError}>Keep going after an error</Toggle>
            <Note level="warn">This is a one-time copy. Changes made on the source after the copy starts are not included, so stop writes on the source first (or accept the gap).</Note>
          </div>

          <div className="flex flex-wrap items-end gap-3">
            <Field label='Type "import" to start'>
              <Input value={confirm} onChange={(e) => setConfirm(e.target.value)} className="w-48" />
            </Field>
            <Button disabled={confirm !== "import" || !valid || start.isPending} onClick={() => start.mutate()}>
              {start.isPending && <Loader2 className="size-4 animate-spin" />} Start migration
            </Button>
          </div>
        </>
      )}
    </div>
  );
}
