"use client";

import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { toast } from "sonner";
import { api, ApiError } from "@/lib/api";
import type { FwChange, FwStatus } from "@/lib/types";

export function useFirewall() {
  return useQuery({
    queryKey: ["firewall"],
    queryFn: () => api.get<FwStatus>("/firewall"),
    // Poll faster while a change waits for confirmation.
    refetchInterval: (q) => (q.state.data?.pending ? 2_000 : 15_000),
  });
}

/** Wraps a firewall change; risky changes surface the confirm banner. */
export function useFirewallChange<T>(path: string, success: (vars: T) => string) {
  const qc = useQueryClient();
  return useMutation({
    mutationFn: (body: T) => api.post<FwChange>(path, body),
    onSuccess: (r, vars) => {
      if (r.needs_confirmation) toast.warning("Confirm the change within 60 seconds or it will be rolled back automatically.");
      else toast.success(success(vars));
      qc.invalidateQueries({ queryKey: ["firewall"] });
      qc.invalidateQueries({ queryKey: ["firewall-mariadb"] });
    },
    onError: (e) => toast.error(e instanceof ApiError ? e.message : "Firewall change failed"),
  });
}
