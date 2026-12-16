"use client";

import { useState } from "react";
import { useRouter } from "next/navigation";
import { Activity, CloudUpload, Eye, EyeOff, GitFork, Loader2, ShieldCheck } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { Wordmark } from "@/components/panel/logo";
import { ThemeToggle } from "@/components/panel/theme-toggle";
import { api, ApiError } from "@/lib/api";

const highlights = [
  { icon: Activity, title: "Monitor", text: "QPS, reads/writes, slow queries and InnoDB health, live." },
  { icon: ShieldCheck, title: "Manage", text: "Databases, users, config, firewall and phpMyAdmin in one place." },
  { icon: GitFork, title: "Replicate", text: "GTID replicas and Galera multi-master clusters in a few clicks." },
  { icon: CloudUpload, title: "Recover", text: "Encrypted S3 backups with point-in-time restore." },
];


export default function LoginPage() {
  const router = useRouter();
  const [email, setEmail] = useState("");
  const [password, setPassword] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [loading, setLoading] = useState(false);
  const [ticket, setTicket] = useState<string | null>(null);
  const [code, setCode] = useState("");
  const [showPw, setShowPw] = useState(false);

  async function onSubmit(e: React.FormEvent) {
    e.preventDefault();
    setLoading(true);
    setError(null);
    try {
      if (ticket) {
        await api.post("/auth/login/2fa", { ticket, code });
        router.replace("/");
        return;
      }
      const res = await api.post<{ needs_2fa?: boolean; ticket?: string }>("/auth/login", { email, password });
      if (res.needs_2fa && res.ticket) {
        setTicket(res.ticket);
        setCode("");
      } else {
        router.replace("/");
      }
    } catch (err) {
      if (ticket && err instanceof ApiError && err.message.startsWith("Sign-in expired")) {
        setTicket(null);
        setPassword("");
      }
      setError(err instanceof ApiError ? err.message : "Login failed");
    } finally {
      setLoading(false);
    }
  }

  return (
    <div className="grid min-h-dvh lg:grid-cols-[1fr_minmax(480px,42%)]">
      {/* Brand panel */}
      <div className="relative hidden overflow-hidden bg-[oklch(0.17_0.012_165)] p-10 text-white lg:flex lg:flex-col">
        <div className="bg-dots absolute inset-0 opacity-[0.35] [--foreground:white]" />
        <div className="absolute -top-40 -left-32 size-[520px] rounded-full bg-[oklch(0.6_0.14_162)] opacity-25 blur-[120px]" />
        <div className="absolute -right-24 -bottom-40 size-[440px] rounded-full bg-[oklch(0.85_0.16_95)] opacity-15 blur-[120px]" />

        <div className="relative">
          <Wordmark on="dark" className="h-9" />
        </div>

        <div className="relative my-auto max-w-md">
          <p className="mb-3 inline-flex items-center gap-2 rounded-full border border-white/15 bg-white/5 px-2.5 py-1 text-xs text-white/70">
            <span className="size-1.5 rounded-full bg-[oklch(0.85_0.17_120)]" />
            MariaDB Management Console
          </p>
          <h1 className="text-3xl leading-tight font-semibold tracking-tight">
            Run production databases
            <br />
            <span className="bg-gradient-to-r from-[oklch(0.78_0.15_160)] to-[oklch(0.88_0.16_100)] bg-clip-text text-transparent">
              with confidence.
            </span>
          </h1>
          <ul className="mt-8 space-y-5">
            {highlights.map(({ icon: Icon, title, text }) => (
              <li key={title} className="flex gap-3">
                <span className="mt-0.5 grid size-8 shrink-0 place-items-center rounded-md border border-white/10 bg-white/5">
                  <Icon className="size-4 text-[oklch(0.82_0.15_150)]" />
                </span>
                <span>
                  <span className="block text-sm font-medium">{title}</span>
                  <span className="block text-[13px] text-white/60">{text}</span>
                </span>
              </li>
            ))}
          </ul>
        </div>

        <p className="relative text-xs text-white/40">Monitor. Manage. Replicate. Recover.</p>
      </div>

      {/* Form */}
      <div className="relative flex items-center justify-center p-6 sm:p-10">
        <div className="absolute top-4 right-4">
          <ThemeToggle />
        </div>
        <form onSubmit={onSubmit} className="w-full max-w-[360px]">
          <div className="mb-8 lg:hidden">
            <Wordmark className="h-8" />
          </div>
          {ticket ? (
            <>
              <h2 className="text-xl font-semibold tracking-tight">Two-factor authentication</h2>
              <p className="mt-1 text-[13px] text-muted-foreground">Enter the 6-digit code from your authenticator app, or a recovery code.</p>
              <div className="mt-7 space-y-1.5">
                <Label htmlFor="code" className="text-[13px]">
                  Authentication code
                </Label>
                <Input
                  id="code"
                  inputMode="text"
                  autoComplete="one-time-code"
                  value={code}
                  onChange={(e) => setCode(e.target.value)}
                  className="h-9 font-mono tracking-widest"
                  placeholder="123456"
                  autoFocus
                  required
                />
              </div>
            </>
          ) : (
            <>
              <h2 className="text-xl font-semibold tracking-tight">Sign in</h2>
              <p className="mt-1 text-[13px] text-muted-foreground">Sign in with your email address and password.</p>

              <div className="mt-7 space-y-4">
                <div className="space-y-1.5">
                  <Label htmlFor="email" className="text-[13px]">
                    Email
                  </Label>
                  <Input
                    id="email"
                    type="text"
                    inputMode="email"
                    autoComplete="username"
                    value={email}
                    onChange={(e) => setEmail(e.target.value)}
                    placeholder="you@company.com"
                    className="h-9"
                    autoFocus
                    required
                  />
                </div>
                <div className="space-y-1.5">
                  <Label htmlFor="password" className="text-[13px]">
                    Password
                  </Label>
                  <div className="relative">
                    <Input
                      id="password"
                      type={showPw ? "text" : "password"}
                      autoComplete="current-password"
                      value={password}
                      onChange={(e) => setPassword(e.target.value)}
                      placeholder="Enter your password"
                      className="h-9 pr-9"
                      required
                    />
                    <button
                      type="button"
                      onClick={() => setShowPw(!showPw)}
                      aria-label={showPw ? "Hide password" : "Show password"}
                      className="absolute inset-y-0 right-0 grid w-9 place-items-center text-muted-foreground hover:text-foreground"
                    >
                      {showPw ? <EyeOff className="size-4" /> : <Eye className="size-4" />}
                    </button>
                  </div>
                </div>
              </div>
            </>
          )}

          {error && (
            <p className="mt-4 rounded-md border border-destructive/25 bg-destructive/5 px-3 py-2 text-[13px] text-destructive">{error}</p>
          )}

          <Button type="submit" disabled={loading} className="mt-6 h-9 w-full">
            {loading && <Loader2 className="animate-spin" />}
            {ticket ? "Verify" : "Continue"}
          </Button>
          {ticket && (
            <button
              type="button"
              onClick={() => {
                setTicket(null);
                setError(null);
              }}
              className="mt-3 w-full text-center text-xs text-muted-foreground hover:text-foreground"
            >
              Back to password
            </button>
          )}

          <p className="mt-6 border-t pt-4 text-xs text-muted-foreground">
            Lost access or locked out?{" "}
            <a
              href="https://github.com/Flarezen-Ltd/MDBConsole#locked-out"
              target="_blank"
              rel="noopener noreferrer"
              className="font-medium text-foreground underline underline-offset-2"
            >
              See how to reset your password or disable 2FA
            </a>
            .
          </p>
        </form>
      </div>
    </div>
  );
}
