import { useCallback, useEffect, useState, type FormEvent } from "react";
import { useOutletContext } from "react-router-dom";
import { ArrowRightLeft, X } from "lucide-react";
import { apiFetch } from "../api/client";
import type { AdminVisitorRow } from "../api/generated/AdminVisitorRow";
import type { AdminVisitorsResponse } from "../api/generated/AdminVisitorsResponse";
import type { GateCodeKind } from "../api/generated/GateCodeKind";
import { useAuth } from "../auth/AuthContext";
import { formatDateTime, spacedPin } from "../lib/datetime";

export function VisitorsPage() {
  const { me } = useAuth();
  const tz = me?.timeZone || "America/Los_Angeles";
  const { refreshNonce } = useOutletContext<{ refreshNonce: number }>();
  const [data, setData] = useState<AdminVisitorsResponse | null>(null);
  const [error, setError] = useState("");
  const [migrating, setMigrating] = useState<AdminVisitorRow | null>(null);
  const [mHousehold, setMHousehold] = useState("");
  const [mLabel, setMLabel] = useState("");
  const [mPin, setMPin] = useState("");
  const [mKind, setMKind] = useState<GateCodeKind>("ongoing");
  const [mError, setMError] = useState("");
  const [working, setWorking] = useState(false);

  const load = useCallback(async () => {
    try {
      const res = await apiFetch<AdminVisitorsResponse>("/api/admin/visitors");
      setData(res);
      setError("");
    } catch (err) {
      setError(err instanceof Error ? err.message : "Could not load visitors.");
    }
  }, []);

  useEffect(() => {
    void load();
  }, [load, refreshNonce]);

  async function assignHousehold(visitorId: string, householdId: string) {
    if (!householdId) return;
    try {
      await apiFetch(`/api/admin/visitors/${encodeURIComponent(visitorId)}/assignment`, {
        method: "PUT",
        body: JSON.stringify({ householdId }),
      });
      await load();
    } catch (err) {
      setError(err instanceof Error ? err.message : "Could not assign visitor.");
    }
  }

  async function submitMigrate(e: FormEvent) {
    e.preventDefault();
    if (!migrating) return;
    setWorking(true);
    setMError("");
    try {
      await apiFetch(`/api/admin/visitors/${encodeURIComponent(migrating.unifi.id)}/migrate`, {
        method: "POST",
        body: JSON.stringify({
          householdId: mHousehold,
          label: mLabel,
          pin: mPin,
          kind: mKind,
        }),
      });
      setMigrating(null);
      await load();
    } catch (err) {
      setMError(err instanceof Error ? err.message : "Migration failed.");
    } finally {
      setWorking(false);
    }
  }

  return (
    <div className="space-y-5">
      <div>
        <p className="text-xs font-semibold tracking-wide text-slate-500 uppercase">Time-bound access</p>
        <h1 className="mt-1 text-2xl font-semibold text-slate-900">Visitors</h1>
      </div>

      {error || data?.inventoryError ? (
        <p className="rounded-xl bg-amber-50 p-3 text-sm text-amber-900">{error || data?.inventoryError}</p>
      ) : null}

      <div className="overflow-x-auto rounded-2xl border border-slate-200 bg-white shadow-xs">
        <table className="w-full text-left text-sm">
          <thead className="border-b border-slate-200 bg-slate-50 text-xs font-semibold text-slate-500 uppercase">
            <tr>
              <th className="px-4 py-3">Visitor</th>
              <th className="px-4 py-3">Household</th>
              <th className="px-4 py-3">Recent Use</th>
              <th className="px-4 py-3">PIN</th>
              <th className="px-4 py-3 text-right">Management</th>
            </tr>
          </thead>
          <tbody className="divide-y divide-slate-200">
            {(data?.visitors || []).map((row) => (
              <tr key={row.unifi.id} className="hover:bg-slate-50/70">
                <td className="px-4 py-3">
                  <p className="font-semibold text-slate-900">{row.unifi.name}</p>
                  <p className="text-xs text-slate-500">{row.unifi.status.toLowerCase()}</p>
                </td>
                <td className="px-4 py-3">
                  <select
                    value={row.householdId || ""}
                    onChange={(e) => void assignHousehold(row.unifi.id, e.target.value)}
                    className="rounded-lg border border-slate-200 bg-white px-2.5 py-1.5 text-xs"
                  >
                    <option value="">Unassigned</option>
                    {(data?.households || []).map((h) => (
                      <option key={h.id} value={h.id}>
                        {h.name}
                      </option>
                    ))}
                  </select>
                </td>
                <td className="px-4 py-3 text-xs text-slate-600">
                  {row.usage?.known ? (
                    <>
                      <p className="font-semibold text-slate-900">{row.usage.useCount} uses</p>
                      <p>
                        {row.usage.lastUsedAt
                          ? `Last ${formatDateTime(row.usage.lastUsedAt, { month: "short", day: "numeric" }, tz)}`
                          : `None in ${row.usage.usageWindowDays}d`}
                      </p>
                    </>
                  ) : (
                    "Not synced"
                  )}
                </td>
                <td className="px-4 py-3">
                  {row.managedPin ? (
                    <span className="pin-digits font-semibold text-slate-900">{spacedPin(row.managedPin)}</span>
                  ) : (
                    <span className="text-xs text-slate-500">{row.unifi.hasPin ? "PIN assigned" : "No PIN"}</span>
                  )}
                </td>
                <td className="px-4 py-3 text-right">
                  {row.managedByGatey ? (
                    <span className="rounded-full bg-emerald-100 px-2.5 py-1 text-xs font-medium text-emerald-800">
                      Managed in Gatey
                    </span>
                  ) : (
                    <button
                      type="button"
                      onClick={() => {
                        setMigrating(row);
                        setMHousehold(row.householdId || data?.households[0]?.id || "");
                        setMLabel(row.unifi.name);
                        setMPin("");
                        setMKind("ongoing");
                        setMError("");
                      }}
                      className="inline-flex items-center gap-1 rounded-lg border border-slate-300 px-2.5 py-1.5 text-xs font-semibold text-slate-800 hover:bg-slate-50"
                    >
                      <ArrowRightLeft className="size-3.5" /> Migrate to Gatey
                    </button>
                  )}
                </td>
              </tr>
            ))}
          </tbody>
        </table>
      </div>

      {migrating ? (
        <div className="fixed inset-0 z-50 flex items-center justify-center bg-black/50 p-4">
          <form onSubmit={submitMigrate} className="w-full max-w-md rounded-2xl bg-white p-5 shadow-xl space-y-3">
            <div className="flex items-center justify-between">
              <h2 className="text-lg font-semibold">Migrate {migrating.unifi.name}</h2>
              <button type="button" onClick={() => setMigrating(null)}>
                <X className="size-5 text-slate-400" />
              </button>
            </div>
            <div>
              <label className="block text-xs font-medium text-slate-600">Household</label>
              <select
                required
                value={mHousehold}
                onChange={(e) => setMHousehold(e.target.value)}
                className="mt-1 w-full rounded-lg border border-slate-300 px-3 py-2 text-sm"
              >
                {(data?.households || []).map((h) => (
                  <option key={h.id} value={h.id}>
                    {h.name}
                  </option>
                ))}
              </select>
            </div>
            <div>
              <label className="block text-xs font-medium text-slate-600">Label</label>
              <input
                required
                value={mLabel}
                onChange={(e) => setMLabel(e.target.value)}
                className="mt-1 w-full rounded-lg border border-slate-300 px-3 py-2 text-sm"
              />
            </div>
            <div className="grid grid-cols-2 gap-3">
              <div>
                <label className="block text-xs font-medium text-slate-600">Type</label>
                <select
                  value={mKind}
                  onChange={(e) => setMKind(e.target.value as GateCodeKind)}
                  className="mt-1 w-full rounded-lg border border-slate-300 px-3 py-2 text-sm"
                >
                  <option value="ongoing">Ongoing</option>
                  <option value="home">Home</option>
                </select>
              </div>
              <div>
                <label className="block text-xs font-medium text-slate-600">Existing 4–6 digit PIN</label>
                <input
                  required
                  value={mPin}
                  onChange={(e) => setMPin(e.target.value.replace(/\D/g, "").slice(0, 6))}
                  className="pin-digits mt-1 w-full rounded-lg border border-slate-300 px-3 py-2 text-sm"
                />
              </div>
            </div>
            {mError ? <p className="text-sm text-red-600">{mError}</p> : null}
            <div className="flex justify-end gap-2 pt-2">
              <button type="button" onClick={() => setMigrating(null)} className="rounded-xl px-4 py-2 text-sm">
                Cancel
              </button>
              <button
                type="submit"
                disabled={working}
                className="rounded-xl bg-slate-900 px-4 py-2 text-sm font-semibold text-white disabled:opacity-50"
              >
                {working ? "Migrating…" : "Migrate"}
              </button>
            </div>
          </form>
        </div>
      ) : null}
    </div>
  );
}
