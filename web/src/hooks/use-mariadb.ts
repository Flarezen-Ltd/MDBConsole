"use client";

import { useQuery } from "@tanstack/react-query";
import { api } from "@/lib/api";
import type { MariaDbStatus } from "@/lib/types";

export function useMariaDbStatus(refetchMs = 5_000) {
  return useQuery({
    queryKey: ["mariadb-status"],
    queryFn: () => api.get<MariaDbStatus>("/mariadb/status"),
    refetchInterval: refetchMs,
  });
}
