"use client";

import { useQuery } from "@tanstack/react-query";
import { api } from "@/lib/api";
import type { Charsets } from "@/lib/types";

export function useCharsets() {
  return useQuery({ queryKey: ["charsets"], queryFn: () => api.get<Charsets>("/databases-meta/charsets"), staleTime: 10 * 60_000 });
}

/** Default collation for a charset: the server's if it matches, else the charset default. */
export function defaultCollation(cs: Charsets | undefined, charset: string): string {
  if (!cs) return "";
  if (cs.server_collation && cs.collations.some((c) => c.name === cs.server_collation && c.charset === charset)) return cs.server_collation;
  return cs.collations.find((c) => c.charset === charset && c.is_default)?.name ?? cs.collations.find((c) => c.charset === charset)?.name ?? "";
}
