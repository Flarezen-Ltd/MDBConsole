"use client";

import { useRef, useState } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { toast } from "sonner";
import { Camera, Loader2, Trash2 } from "lucide-react";
import { api, ApiError } from "@/lib/api";
import type { Me } from "@/lib/types";
import { PanelCard } from "@/components/panel/panel-card";
import { UserAvatar } from "@/components/panel/user-avatar";
import { Button } from "@/components/ui/button";

const SIZE = 256;

/** Centre-crop to a square and shrink, so uploads stay small and every photo looks alike. */
async function toSquareJpeg(file: File): Promise<Blob> {
  const bmp = await createImageBitmap(file);
  const side = Math.min(bmp.width, bmp.height);
  const canvas = document.createElement("canvas");
  canvas.width = canvas.height = SIZE;
  const ctx = canvas.getContext("2d");
  if (!ctx) throw new Error("Your browser can't process images");
  ctx.fillStyle = "#ffffff"; // transparent PNGs get a white background
  ctx.fillRect(0, 0, SIZE, SIZE);
  ctx.drawImage(bmp, (bmp.width - side) / 2, (bmp.height - side) / 2, side, side, 0, 0, SIZE, SIZE);
  bmp.close();
  return new Promise((resolve, reject) => canvas.toBlob((b) => (b ? resolve(b) : reject(new Error("Could not prepare the photo"))), "image/jpeg", 0.88));
}

export function PhotoCard({ me }: { me: Me }) {
  const qc = useQueryClient();
  const input = useRef<HTMLInputElement>(null);
  const [busy, setBusy] = useState(false);
  const label = me.full_name || me.email || me.username;

  async function pick(file: File | undefined) {
    if (!file) return;
    if (!file.type.startsWith("image/")) return toast.error("Choose an image file (PNG, JPEG or WebP)");
    if (file.size > 15 * 1024 * 1024) return toast.error("That image is too large. Choose one under 15 MB.");
    setBusy(true);
    try {
      const blob = await toSquareJpeg(file);
      const res = await fetch("/api/auth/avatar", { method: "POST", credentials: "same-origin", headers: { "x-mdbp-csrf": "1", "content-type": blob.type }, body: blob });
      if (!res.ok) throw new ApiError(res.status, (await res.json().catch(() => null))?.error ?? "Upload failed");
      toast.success("Photo updated");
      await qc.invalidateQueries({ queryKey: ["me"] });
    } catch (e) {
      toast.error(e instanceof Error ? e.message : "Could not use that image");
    } finally {
      setBusy(false);
      if (input.current) input.current.value = "";
    }
  }

  async function remove() {
    setBusy(true);
    try {
      await api.del("/auth/avatar");
      toast.success("Photo removed");
      await qc.invalidateQueries({ queryKey: ["me"] });
    } catch (e) {
      toast.error(e instanceof ApiError ? e.message : "Could not remove the photo");
    } finally {
      setBusy(false);
    }
  }

  return (
    <PanelCard title="Photo" description="Shown next to your name in the header and in the team list.">
      <div className="flex flex-wrap items-center gap-5">
        <UserAvatar id={me.id} version={me.avatar_version} name={label} className="size-24 text-3xl" />
        <div className="space-y-2">
          <div className="flex flex-wrap gap-2">
            <Button onClick={() => input.current?.click()} disabled={busy}>
              {busy ? <Loader2 className="animate-spin" /> : <Camera />} {me.avatar_version > 0 ? "Change photo" : "Upload photo"}
            </Button>
            {me.avatar_version > 0 && (
              <Button variant="outline" onClick={remove} disabled={busy}>
                <Trash2 /> Remove
              </Button>
            )}
          </div>
          <p className="text-xs text-muted-foreground">PNG, JPEG or WebP. It is cropped to a square and resized in your browser.</p>
        </div>
        <input ref={input} type="file" accept="image/png,image/jpeg,image/webp" className="hidden" onChange={(e) => pick(e.target.files?.[0])} />
      </div>
    </PanelCard>
  );
}
