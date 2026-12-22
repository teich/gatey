import { useEffect, useState } from "react";
import { Link } from "react-router-dom";
import { ArrowLeft, Copy, Check } from "lucide-react";
import { apiFetch } from "../api/client";
import type { ShortcutConnectionView } from "../api/generated/ShortcutConnectionView";
import type { ShortcutCreatedResponse } from "../api/generated/ShortcutCreatedResponse";
import type { ShortcutStatusResponse } from "../api/generated/ShortcutStatusResponse";

export function ShortcutsPage() {
  const [connection, setConnection] = useState<ShortcutConnectionView | null>(null);
  const [created, setCreated] = useState<ShortcutCreatedResponse | null>(null);
  const [pending, setPending] = useState(false);
  const [copied, setCopied] = useState(false);
  const [error, setError] = useState("");

  useEffect(() => {
    void apiFetch<ShortcutStatusResponse>("/api/shortcuts")
      .then((res) => setConnection(res.connection))
      .catch((err) => setError(err instanceof Error ? err.message : "Could not load shortcut status."));
  }, []);

  async function createKey() {
    setPending(true);
    setError("");
    try {
      const res = await apiFetch<ShortcutCreatedResponse>("/api/shortcuts", { method: "POST" });
      setCreated(res);
      setConnection(res.connection);
    } catch (err) {
      setError(err instanceof Error ? err.message : "Could not create shortcut key.");
    } finally {
      setPending(false);
    }
  }

  async function disconnect() {
    setPending(true);
    setError("");
    try {
      await apiFetch("/api/shortcuts", { method: "DELETE" });
      setCreated(null);
      setConnection(null);
    } catch (err) {
      setError(err instanceof Error ? err.message : "Could not disconnect shortcut.");
    } finally {
      setPending(false);
    }
  }

  async function copyHeader() {
    if (!created) return;
    await navigator.clipboard.writeText(`Bearer ${created.token}`);
    setCopied(true);
    window.setTimeout(() => setCopied(false), 2000);
  }

  return (
    <div className="space-y-4">
      <Link to="/more" className="inline-flex items-center gap-1.5 text-sm font-medium text-slate-600 hover:text-slate-900">
        <ArrowLeft className="size-4" /> Back
      </Link>
      <div>
        <p className="text-xs font-semibold tracking-wide text-slate-500 uppercase">iPhone Automation</p>
        <h2 className="mt-1 text-xl font-semibold text-slate-900">Open on arrival</h2>
        <p className="mt-1 text-sm text-slate-600">
          Let your iPhone open the gate when you arrive. Your location stays on your phone.
        </p>
      </div>

      {error ? (
        <p role="alert" className="rounded-xl bg-red-50 px-3 py-2 text-sm text-red-700">
          {error}
        </p>
      ) : null}

      <section className="rounded-2xl border border-slate-200 bg-white p-4 shadow-xs space-y-3">
        <h3 className="text-sm font-semibold text-slate-900">1. Create an access key</h3>
        {connection ? (
          <p className="text-xs text-slate-600">
            Active key created {new Date(connection.createdAt).toLocaleDateString()}. Creating a replacement invalidates
            the old key.
          </p>
        ) : null}
        <button
          type="button"
          disabled={pending}
          onClick={() => void createKey()}
          className="rounded-xl bg-slate-900 px-4 py-2.5 text-sm font-semibold text-white hover:bg-slate-800 disabled:opacity-50"
        >
          {pending ? "Working…" : connection ? "Create replacement key" : "Create access key"}
        </button>

        {created ? (
          <div className="space-y-2 rounded-xl bg-slate-50 p-3">
            <p className="text-xs font-medium text-slate-600">POST URL</p>
            <code className="block break-all rounded bg-white px-2 py-1 text-xs">{created.openUrl}</code>
            <p className="text-xs font-medium text-slate-600">Authorization header value</p>
            <div className="flex gap-2">
              <input
                readOnly
                value={`Bearer ${created.token}`}
                onFocus={(e) => e.currentTarget.select()}
                className="flex-1 rounded-lg border border-slate-300 bg-white px-2.5 py-1.5 font-mono text-xs"
              />
              <button
                type="button"
                onClick={() => void copyHeader()}
                className="inline-flex items-center gap-1 rounded-lg bg-slate-900 px-3 py-1.5 text-xs font-semibold text-white"
              >
                {copied ? <Check className="size-3.5" /> : <Copy className="size-3.5" />}
                {copied ? "Copied" : "Copy"}
              </button>
            </div>
          </div>
        ) : null}
      </section>

      {connection ? (
        <section className="rounded-2xl border border-slate-200 bg-white p-4 shadow-xs">
          <button
            type="button"
            disabled={pending}
            onClick={() => void disconnect()}
            className="rounded-xl border border-red-200 px-4 py-2 text-sm font-medium text-red-700 hover:bg-red-50 disabled:opacity-50"
          >
            Disconnect shortcut access
          </button>
        </section>
      ) : null}
    </div>
  );
}
