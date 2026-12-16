"use client";

import Link from "next/link";
import { useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { ArrowUpCircle, Sparkles, X } from "lucide-react";
import { api } from "@/lib/api";
import { useMe } from "@/hooks/use-me";
import { Button } from "@/components/ui/button";
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog";
import { ReleaseList, type UpdateInfo } from "@/components/settings/update-card";

const DISMISS_KEY = "mdbc.update.dismissed";

/** For people who may update the panel: a banner when a newer release exists, and, once after an
 *  update, a summary of what changed. */
export function UpdateNotices() {
  const { can } = useMe();
  const qc = useQueryClient();
  const allowed = can("system.manage");
  const { data } = useQuery({
    queryKey: ["update"],
    queryFn: () => api.get<UpdateInfo>("/update"),
    enabled: allowed,
    staleTime: 30 * 60_000,
    refetchInterval: 6 * 60 * 60_000,
    retry: false,
  });
  const [dismissed, setDismissed] = useState(() => (typeof window === "undefined" ? "" : (window.localStorage.getItem(DISMISS_KEY) ?? "")));
  if (!allowed || !data) return null;

  const showBanner = data.available && data.latest && dismissed !== data.latest;
  const wn = data.whats_new;
  async function closeWhatsNew() {
    await api.post("/update/seen").catch(() => {});
    qc.setQueryData(["update"], { ...data, whats_new: null });
  }

  return (
    <>
      {showBanner && (
        <div className="mb-4 flex flex-wrap items-center gap-3 rounded-lg border border-primary/30 bg-primary/5 px-4 py-2.5 text-[13px]">
          <ArrowUpCircle className="size-4 shrink-0 text-primary" />
          <span className="min-w-0 flex-1">
            <strong className="font-medium">MDBConsole v{data.latest} is available</strong>
            <span className="text-muted-foreground"> — you have v{data.current}.</span>
          </span>
          <Button size="sm" variant="outline" render={<Link href="/settings#updates" />} nativeButton={false}>
            See what&apos;s new
          </Button>
          <button
            aria-label="Dismiss"
            className="text-muted-foreground hover:text-foreground"
            onClick={() => {
              window.localStorage.setItem(DISMISS_KEY, data.latest ?? "");
              setDismissed(data.latest ?? "");
            }}
          >
            <X className="size-4" />
          </button>
        </div>
      )}
      {wn && (
        <Dialog open onOpenChange={(o) => !o && closeWhatsNew()}>
          <DialogContent className="max-h-[85vh] overflow-y-auto sm:max-w-xl">
            <DialogHeader>
              <DialogTitle className="flex items-center gap-2">
                <Sparkles className="size-4 text-primary" /> Updated to v{wn.to}
              </DialogTitle>
              <DialogDescription>You were on v{wn.from}. Here is what changed.</DialogDescription>
            </DialogHeader>
            <ReleaseList releases={wn.releases} empty="Release notes are not available right now. See the changelog on GitHub." />
            <DialogFooter>
              <Button onClick={closeWhatsNew}>Got it</Button>
            </DialogFooter>
          </DialogContent>
        </Dialog>
      )}
    </>
  );
}
