import { useCallback, useEffect, useMemo, useState, type FormEvent } from "react";
import { Check, Copy, Plus, RefreshCw, Trash2 } from "lucide-react";
import { apiFetch } from "../api/client";
import type { AdminAccessResponse } from "../api/generated/AdminAccessResponse";
import type { ApiTokenView } from "../api/generated/ApiTokenView";
import type { AuditEvent } from "../api/generated/AuditEvent";
import type { TwilioEvent } from "../api/generated/TwilioEvent";
import { useAuth } from "../auth/AuthContext";
import { formatDateTime } from "../lib/datetime";

export function AccessHistoryPage() {
  const { me } = useAuth();
  const tz = me?.timeZone || "America/Los_Angeles";
  const [data, setData] = useState<AdminAccessResponse | null>(null);
  const [query, setQuery] = useState("");
  const [syncing, setSyncing] = useState(false);
  const [error, setError] = useState("");

  const load = useCallback(async () => {
    try {
      setData(await apiFetch<AdminAccessResponse>("/api/admin/access"));
      setError("");
    } catch (err) {
      setError(err instanceof Error ? err.message : "Could not load access history.");
    }
  }, []);

  useEffect(() => {
    void load();
  }, [load]);

  async function syncNow() {
    setSyncing(true);
    try {
      await apiFetch("/api/admin/access/sync", { method: "POST" });
      await load();
    } catch (err) {
      setError(err instanceof Error ? err.message : "Sync failed.");
    } finally {
      setSyncing(false);
    }
  }

  const filtered = useMemo(() => {
    const q = query.trim().toLowerCase();
    if (!q) return data?.events || [];
    return (data?.events || []).filter((e) =>
      [e.actorName, e.householdName || "", e.result, e.credentialProvider, e.displayMessage]
        .join(" ")
        .toLowerCase()
        .includes(q),
    );
  }, [data, query]);

  return (
    <div className="space-y-5">
      <div className="flex flex-wrap items-end justify-between gap-4">
        <div>
          <p className="text-xs font-semibold tracking-wide text-slate-500 uppercase">Physical gate history</p>
          <h1 className="mt-1 text-2xl font-semibold text-slate-900">Access History</h1>
        </div>
        <button
          type="button"
          disabled={syncing}
          onClick={() => void syncNow()}
          className="inline-flex items-center gap-1.5 rounded-xl bg-slate-900 px-3.5 py-2 text-sm font-semibold text-white disabled:opacity-50"
        >
          <RefreshCw className={`size-4 ${syncing ? "animate-spin" : ""}`} />
          Sync UniFi logs
        </button>
      </div>

      {error || data?.status.lastError ? (
        <p className="rounded-xl bg-red-50 p-3 text-sm text-red-700">{error || data?.status.lastError}</p>
      ) : null}

      {data ? (
        <div className="grid gap-3 sm:grid-cols-2 lg:grid-cols-4">
          <div className="rounded-2xl border border-slate-200 bg-white p-4">
            <span className="text-xs text-slate-500">Granted ({data.totals.windowDays}d)</span>
            <strong className="mt-1 block text-2xl">{data.totals.granted}</strong>
          </div>
          <div className="rounded-2xl border border-slate-200 bg-white p-4">
            <span className="text-xs text-slate-500">PIN uses</span>
            <strong className="mt-1 block text-2xl">{data.totals.pinUses}</strong>
          </div>
          <div className="rounded-2xl border border-slate-200 bg-white p-4">
            <span className="text-xs text-slate-500">Blocked attempts</span>
            <strong className="mt-1 block text-2xl">{data.totals.blocked}</strong>
          </div>
          <div className="rounded-2xl border border-slate-200 bg-white p-4">
            <span className="text-xs text-slate-500">Last synced</span>
            <strong className="mt-1 block text-sm">
              {data.status.lastSucceededAt
                ? formatDateTime(data.status.lastSucceededAt, { month: "short", day: "numeric", hour: "numeric", minute: "2-digit" }, tz)
                : "Not yet"}
            </strong>
          </div>
        </div>
      ) : null}

      <input
        type="search"
        placeholder="Filter by person, household, result, or method…"
        value={query}
        onChange={(e) => setQuery(e.target.value)}
        className="w-full max-w-md rounded-xl border border-slate-300 bg-white px-3.5 py-2 text-sm"
      />

      <div className="overflow-x-auto rounded-2xl border border-slate-200 bg-white shadow-xs">
        <table className="w-full text-left text-sm">
          <thead className="border-b border-slate-200 bg-slate-50 text-xs font-semibold text-slate-500 uppercase">
            <tr>
              <th className="px-4 py-3">Time</th>
              <th className="px-4 py-3">Actor</th>
              <th className="px-4 py-3">Household</th>
              <th className="px-4 py-3">Method</th>
              <th className="px-4 py-3">Result</th>
            </tr>
          </thead>
          <tbody className="divide-y divide-slate-200">
            {filtered.map((ev) => (
              <tr key={ev.id} className="hover:bg-slate-50/70">
                <td className="px-4 py-2.5 text-xs whitespace-nowrap text-slate-600">
                  {formatDateTime(ev.occurredAt, { month: "short", day: "numeric", hour: "numeric", minute: "2-digit" }, tz)}
                </td>
                <td className="px-4 py-2.5 font-medium text-slate-900">{ev.actorName}</td>
                <td className="px-4 py-2.5 text-slate-600">{ev.householdName || "—"}</td>
                <td className="px-4 py-2.5 text-xs text-slate-500">{ev.credentialProvider || ev.actorType}</td>
                <td className="px-4 py-2.5">
                  <span
                    className={`rounded-full px-2 py-0.5 text-xs font-medium ${
                      ev.result === "ACCESS"
                        ? "bg-emerald-100 text-emerald-800"
                        : ev.result === "BLOCKED"
                          ? "bg-red-100 text-red-800"
                          : "bg-slate-100 text-slate-700"
                    }`}
                  >
                    {ev.result || "—"}
                  </span>
                </td>
              </tr>
            ))}
          </tbody>
        </table>
      </div>
    </div>
  );
}

export function CallsPage() {
  const { me } = useAuth();
  const tz = me?.timeZone || "America/Los_Angeles";
  const [events, setEvents] = useState<TwilioEvent[]>([]);

  useEffect(() => {
    void apiFetch<{ events: TwilioEvent[] }>("/api/admin/calls")
      .then((res) => setEvents(res.events))
      .catch(() => undefined);
  }, []);

  return (
    <div className="space-y-5">
      <div>
        <p className="text-xs font-semibold tracking-wide text-slate-500 uppercase">Twilio Call-to-Open</p>
        <h1 className="mt-1 text-2xl font-semibold text-slate-900">Calls</h1>
      </div>
      <div className="overflow-x-auto rounded-2xl border border-slate-200 bg-white shadow-xs">
        <table className="w-full text-left text-sm">
          <thead className="border-b border-slate-200 bg-slate-50 text-xs font-semibold text-slate-500 uppercase">
            <tr>
              <th className="px-4 py-3">Time</th>
              <th className="px-4 py-3">Caller</th>
              <th className="px-4 py-3">Person / Household</th>
              <th className="px-4 py-3">Event</th>
              <th className="px-4 py-3">Detail</th>
            </tr>
          </thead>
          <tbody className="divide-y divide-slate-200">
            {events.map((ev) => (
              <tr key={ev.id}>
                <td className="px-4 py-2.5 text-xs whitespace-nowrap text-slate-600">
                  {formatDateTime(ev.occurredAt, { month: "short", day: "numeric", hour: "numeric", minute: "2-digit" }, tz)}
                </td>
                <td className="px-4 py-2.5 font-mono text-xs">{ev.callerE164 || "—"}</td>
                <td className="px-4 py-2.5 text-xs">
                  {ev.actorName ? `${ev.actorName} (${ev.householdName || "—"})` : "Unauthorized"}
                </td>
                <td className="px-4 py-2.5 font-medium">{ev.event}</td>
                <td className="px-4 py-2.5 text-xs text-slate-600">{ev.detail}</td>
              </tr>
            ))}
          </tbody>
        </table>
      </div>
    </div>
  );
}

export function ActivityPage() {
  const { me } = useAuth();
  const tz = me?.timeZone || "America/Los_Angeles";
  const [events, setEvents] = useState<AuditEvent[]>([]);

  useEffect(() => {
    void apiFetch<{ events: AuditEvent[] }>("/api/admin/activity")
      .then((res) => setEvents(res.events))
      .catch(() => undefined);
  }, []);

  return (
    <div className="space-y-5">
      <div>
        <p className="text-xs font-semibold tracking-wide text-slate-500 uppercase">Gatey actions</p>
        <h1 className="mt-1 text-2xl font-semibold text-slate-900">Audit Log</h1>
      </div>
      <div className="overflow-x-auto rounded-2xl border border-slate-200 bg-white shadow-xs">
        <table className="w-full text-left text-sm">
          <thead className="border-b border-slate-200 bg-slate-50 text-xs font-semibold text-slate-500 uppercase">
            <tr>
              <th className="px-4 py-3">Time</th>
              <th className="px-4 py-3">Actor</th>
              <th className="px-4 py-3">Household</th>
              <th className="px-4 py-3">Action</th>
              <th className="px-4 py-3">Outcome</th>
            </tr>
          </thead>
          <tbody className="divide-y divide-slate-200">
            {events.map((ev) => (
              <tr key={ev.id}>
                <td className="px-4 py-2.5 text-xs whitespace-nowrap text-slate-600">
                  {formatDateTime(ev.occurredAt, { month: "short", day: "numeric", hour: "numeric", minute: "2-digit" }, tz)}
                </td>
                <td className="px-4 py-2.5 font-medium">{ev.actorName}</td>
                <td className="px-4 py-2.5 text-slate-600">{ev.householdName || "—"}</td>
                <td className="px-4 py-2.5 font-mono text-xs">{ev.action}</td>
                <td className="px-4 py-2.5">
                  <span
                    className={`rounded-full px-2 py-0.5 text-xs font-medium ${
                      ev.outcome === "succeeded" ? "bg-emerald-100 text-emerald-800" : "bg-red-100 text-red-800"
                    }`}
                  >
                    {ev.outcome}
                  </span>
                </td>
              </tr>
            ))}
          </tbody>
        </table>
      </div>
    </div>
  );
}

export function TokensPage() {
  const [tokens, setTokens] = useState<ApiTokenView[]>([]);
  const [name, setName] = useState("");
  const [kind, setKind] = useState<"home_assistant" | "mobile_app" | "api">("home_assistant");
  const [scopes, setScopes] = useState("gate:read,gate:open,cameras:read");
  const [secret, setSecret] = useState("");
  const [copied, setCopied] = useState(false);
  const [error, setError] = useState("");

  const load = useCallback(async () => {
    const res = await apiFetch<{ tokens: ApiTokenView[] }>("/api/admin/tokens");
    setTokens(res.tokens);
  }, []);

  useEffect(() => {
    void load().catch(() => undefined);
  }, [load]);

  async function createToken(e: FormEvent) {
    e.preventDefault();
    setError("");
    try {
      const res = await apiFetch<{ secret: string }>("/api/admin/tokens", {
        method: "POST",
        body: JSON.stringify({
          name,
          kind,
          scopes: scopes
            .split(",")
            .map((s) => s.trim())
            .filter(Boolean),
          userId: null,
          cooldownSecs: 0,
        }),
      });
      setSecret(res.secret);
      setName("");
      await load();
    } catch (err) {
      setError(err instanceof Error ? err.message : "Could not create token.");
    }
  }

  async function revoke(id: string) {
    if (!window.confirm("Revoke this API token?")) return;
    await apiFetch(`/api/admin/tokens/${encodeURIComponent(id)}`, { method: "DELETE" });
    await load();
  }

  return (
    <div className="space-y-5">
      <div>
        <p className="text-xs font-semibold tracking-wide text-slate-500 uppercase">Integrations</p>
        <h1 className="mt-1 text-2xl font-semibold text-slate-900">API Tokens</h1>
        <p className="mt-1 text-sm text-slate-600">
          Create scoped Bearer tokens for Home Assistant, a native iOS app, or custom automations.
        </p>
      </div>

      <form
        onSubmit={createToken}
        className="grid gap-3 rounded-2xl border border-slate-200 bg-white p-4 shadow-xs md:grid-cols-4"
      >
        <input
          required
          placeholder="Token name (e.g. Home Assistant)"
          value={name}
          onChange={(e) => setName(e.target.value)}
          className="rounded-lg border border-slate-300 px-3 py-2 text-sm"
        />
        <select
          value={kind}
          onChange={(e) => setKind(e.target.value as "home_assistant" | "mobile_app" | "api")}
          className="rounded-lg border border-slate-300 px-3 py-2 text-sm"
        >
          <option value="home_assistant">Home Assistant</option>
          <option value="mobile_app">Mobile App</option>
          <option value="api">General API</option>
        </select>
        <input
          value={scopes}
          onChange={(e) => setScopes(e.target.value)}
          className="rounded-lg border border-slate-300 px-3 py-2 font-mono text-xs"
        />
        <button
          type="submit"
          className="inline-flex items-center justify-center gap-1.5 rounded-xl bg-slate-900 px-4 py-2 text-sm font-semibold text-white hover:bg-slate-800"
        >
          <Plus className="size-4" /> Create token
        </button>
      </form>

      {error ? <p className="text-sm text-red-600">{error}</p> : null}

      {secret ? (
        <div className="rounded-2xl border border-emerald-200 bg-emerald-50 p-4 space-y-2">
          <p className="text-sm font-semibold text-emerald-950">Copy your new Bearer token (shown once):</p>
          <div className="flex gap-2">
            <input
              readOnly
              value={secret}
              onFocus={(e) => e.currentTarget.select()}
              className="flex-1 rounded-lg border border-emerald-300 bg-white px-3 py-1.5 font-mono text-xs"
            />
            <button
              type="button"
              onClick={async () => {
                await navigator.clipboard.writeText(secret);
                setCopied(true);
                window.setTimeout(() => setCopied(false), 2000);
              }}
              className="inline-flex items-center gap-1 rounded-lg bg-emerald-900 px-3 py-1.5 text-xs font-semibold text-white"
            >
              {copied ? <Check className="size-3.5" /> : <Copy className="size-3.5" />}
              {copied ? "Copied" : "Copy"}
            </button>
          </div>
        </div>
      ) : null}

      <div className="overflow-x-auto rounded-2xl border border-slate-200 bg-white shadow-xs">
        <table className="w-full text-left text-sm">
          <thead className="border-b border-slate-200 bg-slate-50 text-xs font-semibold text-slate-500 uppercase">
            <tr>
              <th className="px-4 py-3">Name</th>
              <th className="px-4 py-3">Kind</th>
              <th className="px-4 py-3">Scopes</th>
              <th className="px-4 py-3">Owner</th>
              <th className="px-4 py-3 text-right">Action</th>
            </tr>
          </thead>
          <tbody className="divide-y divide-slate-200">
            {tokens.map((t) => (
              <tr key={t.id}>
                <td className="px-4 py-2.5 font-medium text-slate-900">{t.name}</td>
                <td className="px-4 py-2.5 text-xs text-slate-600">{t.kind}</td>
                <td className="px-4 py-2.5 font-mono text-xs text-slate-600">{t.scopes.join(", ")}</td>
                <td className="px-4 py-2.5 text-xs text-slate-600">{t.userName || "System integration"}</td>
                <td className="px-4 py-2.5 text-right">
                  <button
                    type="button"
                    onClick={() => void revoke(t.id)}
                    className="rounded-lg border border-red-200 p-1.5 text-red-600 hover:bg-red-50"
                  >
                    <Trash2 className="size-4" />
                  </button>
                </td>
              </tr>
            ))}
          </tbody>
        </table>
      </div>
    </div>
  );
}
