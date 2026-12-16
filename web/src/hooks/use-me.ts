"use client";

import { useQuery } from "@tanstack/react-query";
import { api } from "@/lib/api";
import type { Me } from "@/lib/types";

/** Who is signed in, and what their role allows. The server enforces the same rules. */
export function useMe() {
  const q = useQuery({ queryKey: ["me"], queryFn: () => api.get<Me>("/auth/me"), staleTime: 60_000 });
  const me = q.data;
  /** True when the role has the permission (or any of them, when a list is given). */
  const can = (perm?: string | string[]) => {
    if (!perm || (Array.isArray(perm) && perm.length === 0)) return true;
    if (!me) return false;
    const list = Array.isArray(perm) ? perm : [perm];
    return me.permissions.includes("*") || list.some((p) => me.permissions.includes(p));
  };
  return { ...q, me, can };
}
