import { useEffect, useRef } from "react";
import type { GateyEvent } from "./generated/GateyEvent";

export class ApiError extends Error {
  constructor(
    message: string,
    readonly status: number,
  ) {
    super(message);
  }
}

export async function apiFetch<T>(url: string, init: RequestInit = {}): Promise<T> {
  const headers = new Headers(init.headers);
  if (init.body && !headers.has("Content-Type")) {
    headers.set("Content-Type", "application/json");
  }
  const res = await fetch(url, {
    ...init,
    credentials: "same-origin",
    headers,
    cache: "no-store",
  });
  if (res.status === 204) return undefined as T;
  const text = await res.text();
  let data: Record<string, unknown> = {};
  try {
    data = text ? (JSON.parse(text) as Record<string, unknown>) : {};
  } catch {
    data = {};
  }
  if (!res.ok) {
    throw new ApiError(
      typeof data.error === "string"
        ? data.error
        : typeof data.message === "string"
          ? data.message
          : `Request failed (${res.status})`,
      res.status,
    );
  }
  return data as T;
}

/**
 * Subscribes to the server's single SSE channel (`/api/events`) for live gate state,
 * party mode, gate-code changes, and inventory updates. Automatically reconnects.
 */
export function useGateyEvents(enabled: boolean, onEvent: (ev: GateyEvent) => void) {
  const handlerRef = useRef(onEvent);
  handlerRef.current = onEvent;

  useEffect(() => {
    if (!enabled) return;
    let source: EventSource | null = null;
    let reconnectTimer: number | undefined;
    let closed = false;

    function connect() {
      if (closed) return;
      source = new EventSource("/api/events", { withCredentials: true });
      source.onmessage = (msg) => {
        try {
          const parsed = JSON.parse(msg.data) as GateyEvent;
          handlerRef.current(parsed);
        } catch {
          // Ignore malformed keepalive frames
        }
      };
      source.onerror = () => {
        source?.close();
        source = null;
        if (!closed) {
          reconnectTimer = window.setTimeout(connect, 3_000);
        }
      };
    }

    connect();
    return () => {
      closed = true;
      window.clearTimeout(reconnectTimer);
      source?.close();
    };
  }, [enabled]);
}
