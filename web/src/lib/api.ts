// Thin fetch wrapper for the mdbpanel REST API.

export class ApiError extends Error {
  constructor(public status: number, message: string) {
    super(message);
  }
}

const CSRF_HEADER = "x-mdbp-csrf";

async function request<T>(method: string, path: string, body?: unknown): Promise<T> {
  const headers: Record<string, string> = { [CSRF_HEADER]: "1" };
  if (body !== undefined) headers["content-type"] = "application/json";
  const res = await fetch(`/api${path}`, {
    method,
    headers,
    credentials: "same-origin",
    body: body === undefined ? undefined : JSON.stringify(body),
  });
  if (res.status === 401 && !path.startsWith("/auth/login")) {
    if (typeof window !== "undefined" && !window.location.pathname.startsWith("/login")) {
      window.location.href = "/login";
    }
  }
  const text = await res.text();
  const data = text ? safeJson(text) : null;
  if (!res.ok) {
    const msg = (data && typeof data === "object" && "error" in data ? String(data.error) : text) || res.statusText;
    throw new ApiError(res.status, msg);
  }
  return data as T;
}

function safeJson(t: string): unknown {
  try {
    return JSON.parse(t);
  } catch {
    return t;
  }
}

export const api = {
  get: <T>(path: string) => request<T>("GET", path),
  post: <T>(path: string, body?: unknown) => request<T>("POST", path, body ?? {}),
  put: <T>(path: string, body?: unknown) => request<T>("PUT", path, body ?? {}),
  del: <T>(path: string) => request<T>("DELETE", path),
};

export function wsUrl(path: string): string {
  const proto = window.location.protocol === "https:" ? "wss:" : "ws:";
  // In dev the Next server can't proxy websockets, so talk to the API directly.
  const host =
    process.env.NODE_ENV === "development"
      ? (process.env.NEXT_PUBLIC_API_HOST ?? "127.0.0.1:18443")
      : window.location.host;
  return `${proto}//${host}/api${path}`;
}
