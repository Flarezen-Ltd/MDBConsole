"use client";

import { useState } from "react";
import { useRouter } from "next/navigation";
import { Database, Loader2, LockKeyhole, ShieldCheck, CloudUpload, Activity } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { api, ApiError } from "@/lib/api";

const highlights = [
  { icon: Activity, text: "Live metrics: QPS, reads/writes, slow queries" },
  { icon: CloudUpload, text: "Encrypted S3 backups with point-in-time restore" },
  { icon: ShieldCheck, text: "Firewall, users & access control in one place" },
];

export default function LoginPage() {
  const router = useRouter();
  const [username, setUsername] = useState("admin");
  const [password, setPassword] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [loading, setLoading] = useState(false);

  async function onSubmit(e: React.FormEvent) {
    e.preventDefault();
    setLoading(true);
    setError(null);
    try {
      await api.post("/auth/login", { username, password });
      router.replace("/");
    } catch (err) {
      setError(err instanceof ApiError ? err.message : "Login failed");
    } finally {
      setLoading(false);
    }
  }

  return (
    <div className="grid min-h-dvh lg:grid-cols-2">
      {/* Brand side */}
      <div className="relative hidden overflow-hidden bg-brand-gradient p-12 text-white lg:flex lg:flex-col lg:justify-between">
        <div className="absolute inset-0 bg-grid opacity-30" />
        <div className="absolute -right-24 -bottom-24 size-96 rounded-full bg-white/10 blur-3xl" />
        <div className="relative flex items-center gap-3 text-lg font-semibold">
          <span className="grid size-10 place-items-center rounded-xl bg-white/15 backdrop-blur">
            <Database className="size-5" />
          </span>
          MariaDB Panel
        </div>
        <div className="relative space-y-8">
          <h1 className="text-4xl leading-tight font-bold tracking-tight">
            Your database server,
            <br />
            beautifully managed.
          </h1>
          <ul className="space-y-4">
            {highlights.map(({ icon: Icon, text }) => (
              <li key={text} className="flex items-center gap-3 text-white/90">
                <span className="grid size-8 place-items-center rounded-lg bg-white/15">
                  <Icon className="size-4" />
                </span>
                {text}
              </li>
            ))}
          </ul>
        </div>
        <p className="relative text-sm text-white/70">Install · Monitor · Tune · Backup · Restore</p>
      </div>

      {/* Form side */}
      <div className="flex items-center justify-center bg-grid p-6">
        <form
          onSubmit={onSubmit}
          className="w-full max-w-sm space-y-6 rounded-2xl border bg-card/90 p-8 shadow-xl shadow-primary/5 backdrop-blur"
        >
          <div className="space-y-2 text-center">
            <span className="mx-auto grid size-12 place-items-center rounded-2xl bg-brand-gradient text-white shadow-lg shadow-primary/30">
              <LockKeyhole className="size-5" />
            </span>
            <h2 className="text-2xl font-semibold tracking-tight">Welcome back</h2>
            <p className="text-sm text-muted-foreground">Sign in with the credentials shown after installation.</p>
          </div>

          <div className="space-y-4">
            <div className="space-y-2">
              <Label htmlFor="username">Username</Label>
              <Input
                id="username"
                autoComplete="username"
                value={username}
                onChange={(e) => setUsername(e.target.value)}
                className="h-10"
                required
              />
            </div>
            <div className="space-y-2">
              <Label htmlFor="password">Password</Label>
              <Input
                id="password"
                type="password"
                autoComplete="current-password"
                value={password}
                onChange={(e) => setPassword(e.target.value)}
                className="h-10"
                autoFocus
                required
              />
            </div>
          </div>

          {error && (
            <p className="rounded-lg border border-destructive/30 bg-destructive/10 px-3 py-2 text-sm text-destructive">
              {error}
            </p>
          )}

          <Button type="submit" disabled={loading} className="h-10 w-full bg-brand-gradient text-white shadow-md shadow-primary/25 hover:opacity-90">
            {loading && <Loader2 className="animate-spin" />}
            Sign in
          </Button>
          <p className="text-center text-xs text-muted-foreground">
            Forgot it? Run <code className="rounded bg-muted px-1 py-0.5">mdbpanel reset-password</code> on the server.
          </p>
        </form>
      </div>
    </div>
  );
}
