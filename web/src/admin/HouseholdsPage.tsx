import { useCallback, useEffect, useState, type FormEvent } from "react";
import { useOutletContext } from "react-router-dom";
import { HousePlus, KeyRound, Pencil, Trash2, X } from "lucide-react";
import { apiFetch } from "../api/client";
import type { HouseholdAdminRecord } from "../api/generated/HouseholdAdminRecord";
import { spacedPin } from "../lib/datetime";

export function HouseholdsPage() {
  const { refreshNonce } = useOutletContext<{ refreshNonce: number }>();
  const [households, setHouseholds] = useState<HouseholdAdminRecord[]>([]);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState("");
  const [createOpen, setCreateOpen] = useState(false);
  const [editing, setEditing] = useState<HouseholdAdminRecord | null>(null);
  const [name, setName] = useState("");
  const [slug, setSlug] = useState("");
  const [pin, setPin] = useState("");
  const [modalError, setModalError] = useState("");
  const [working, setWorking] = useState(false);

  const load = useCallback(async () => {
    try {
      const res = await apiFetch<{ households: HouseholdAdminRecord[] }>("/api/admin/households");
      setHouseholds(res.households);
      setError("");
    } catch (err) {
      setError(err instanceof Error ? err.message : "Could not load households.");
    } finally {
      setLoading(false);
    }
  }, []);

  useEffect(() => {
    void load();
  }, [load, refreshNonce]);

  async function createHousehold(e: FormEvent) {
    e.preventDefault();
    setWorking(true);
    setModalError("");
    try {
      await apiFetch("/api/admin/households", {
        method: "POST",
        body: JSON.stringify({ name, slug: slug || null }),
      });
      setCreateOpen(false);
      await load();
    } catch (err) {
      setModalError(err instanceof Error ? err.message : "Could not create household.");
    } finally {
      setWorking(false);
    }
  }

  async function saveHousehold(e: FormEvent) {
    e.preventDefault();
    if (!editing) return;
    setWorking(true);
    setModalError("");
    try {
      await apiFetch(`/api/admin/households/${encodeURIComponent(editing.id)}`, {
        method: "PATCH",
        body: JSON.stringify({ name, slug }),
      });
      setEditing(null);
      await load();
    } catch (err) {
      setModalError(err instanceof Error ? err.message : "Could not update household.");
    } finally {
      setWorking(false);
    }
  }

  async function saveHomeCode() {
    if (!editing) return;
    setWorking(true);
    setModalError("");
    try {
      await apiFetch(`/api/admin/households/${encodeURIComponent(editing.id)}/gate-code`, {
        method: editing.gateCode ? "PATCH" : "POST",
        body: JSON.stringify({ pin: pin.trim() || null }),
      });
      setEditing(null);
      await load();
    } catch (err) {
      setModalError(err instanceof Error ? err.message : "Could not save gate code.");
    } finally {
      setWorking(false);
    }
  }

  async function removeHomeCode() {
    if (!editing?.gateCode || !window.confirm(`Disable ${editing.name}'s home gate code?`)) return;
    setWorking(true);
    setModalError("");
    try {
      await apiFetch(`/api/admin/households/${encodeURIComponent(editing.id)}/gate-code`, {
        method: "DELETE",
      });
      setEditing(null);
      await load();
    } catch (err) {
      setModalError(err instanceof Error ? err.message : "Could not remove gate code.");
    } finally {
      setWorking(false);
    }
  }

  async function deleteHousehold(h: HouseholdAdminRecord) {
    if (!window.confirm(`Delete household "${h.name}"?`)) return;
    try {
      await apiFetch(`/api/admin/households/${encodeURIComponent(h.id)}`, { method: "DELETE" });
      await load();
    } catch (err) {
      setError(err instanceof Error ? err.message : "Could not delete household.");
    }
  }

  return (
    <div className="space-y-5">
      <div className="flex flex-wrap items-end justify-between gap-4">
        <div>
          <p className="text-xs font-semibold tracking-wide text-slate-500 uppercase">Residents & shared codes</p>
          <h1 className="mt-1 text-2xl font-semibold text-slate-900">Households</h1>
        </div>
        <button
          type="button"
          onClick={() => {
            setName("");
            setSlug("");
            setModalError("");
            setCreateOpen(true);
          }}
          className="inline-flex items-center gap-1.5 rounded-xl bg-slate-900 px-3.5 py-2 text-sm font-semibold text-white hover:bg-slate-800"
        >
          <HousePlus className="size-4" /> Add household
        </button>
      </div>

      {error ? <p className="rounded-xl bg-red-50 p-3 text-sm text-red-700">{error}</p> : null}

      <div className="overflow-hidden rounded-2xl border border-slate-200 bg-white shadow-xs">
        <table className="w-full text-left text-sm">
          <thead className="border-b border-slate-200 bg-slate-50 text-xs font-semibold text-slate-500 uppercase">
            <tr>
              <th className="px-4 py-3">Household</th>
              <th className="px-4 py-3">Residents</th>
              <th className="px-4 py-3">Home Code</th>
              <th className="px-4 py-3 text-right">Actions</th>
            </tr>
          </thead>
          <tbody className="divide-y divide-slate-200">
            {loading ? (
              <tr>
                <td colSpan={4} className="px-4 py-8 text-center text-slate-500">
                  Loading…
                </td>
              </tr>
            ) : (
              households.map((h) => (
                <tr key={h.id} className="hover:bg-slate-50/70">
                  <td className="px-4 py-3">
                    <p className="font-semibold text-slate-900">{h.name}</p>
                    <p className="font-mono text-xs text-slate-500">{h.slug}</p>
                  </td>
                  <td className="px-4 py-3">
                    {h.members.length === 0 ? (
                      <span className="text-slate-400">No residents</span>
                    ) : (
                      <div className="flex flex-wrap gap-1.5">
                        {h.members.map((m) => (
                          <span
                            key={m.id}
                            className={`rounded-full px-2.5 py-0.5 text-xs font-medium ${
                              m.disabled ? "bg-red-100 text-red-700 line-through" : "bg-slate-100 text-slate-800"
                            }`}
                          >
                            {m.name}
                          </span>
                        ))}
                      </div>
                    )}
                  </td>
                  <td className="px-4 py-3">
                    {h.gateCode ? (
                      <span className="pin-digits font-semibold text-slate-900">{spacedPin(h.gateCode.pin)}</span>
                    ) : (
                      <span className="text-slate-400">Not set</span>
                    )}
                  </td>
                  <td className="px-4 py-3 text-right">
                    <div className="inline-flex gap-1.5">
                      <button
                        type="button"
                        onClick={() => {
                          setEditing(h);
                          setName(h.name);
                          setSlug(h.slug);
                          setPin(h.gateCode?.pin || "");
                          setModalError("");
                        }}
                        className="rounded-lg border border-slate-200 p-2 text-slate-700 hover:bg-slate-100"
                        aria-label={`Edit ${h.name}`}
                      >
                        <Pencil className="size-4" />
                      </button>
                      {!h.isProtected ? (
                        <button
                          type="button"
                          onClick={() => void deleteHousehold(h)}
                          className="rounded-lg border border-red-200 p-2 text-red-600 hover:bg-red-50"
                          aria-label={`Delete ${h.name}`}
                        >
                          <Trash2 className="size-4" />
                        </button>
                      ) : null}
                    </div>
                  </td>
                </tr>
              ))
            )}
          </tbody>
        </table>
      </div>

      {/* Create Modal */}
      {createOpen ? (
        <div className="fixed inset-0 z-50 flex items-center justify-center bg-black/50 p-4">
          <form onSubmit={createHousehold} className="w-full max-w-md rounded-2xl bg-white p-5 shadow-xl space-y-4">
            <div className="flex items-center justify-between">
              <h2 className="text-lg font-semibold">Add household</h2>
              <button type="button" onClick={() => setCreateOpen(false)}>
                <X className="size-5 text-slate-400" />
              </button>
            </div>
            <div>
              <label className="block text-xs font-medium text-slate-600">Household name</label>
              <input
                required
                value={name}
                onChange={(e) => setName(e.target.value)}
                placeholder="Smith household"
                className="mt-1 w-full rounded-lg border border-slate-300 px-3 py-2 text-sm"
              />
            </div>
            <div>
              <label className="block text-xs font-medium text-slate-600">Slug (optional)</label>
              <input
                value={slug}
                onChange={(e) => setSlug(e.target.value)}
                placeholder="smith-household"
                className="mt-1 w-full rounded-lg border border-slate-300 px-3 py-2 font-mono text-sm"
              />
            </div>
            {modalError ? <p className="text-sm text-red-600">{modalError}</p> : null}
            <div className="flex justify-end gap-2">
              <button type="button" onClick={() => setCreateOpen(false)} className="rounded-xl px-4 py-2 text-sm">
                Cancel
              </button>
              <button
                type="submit"
                disabled={working}
                className="rounded-xl bg-slate-900 px-4 py-2 text-sm font-semibold text-white disabled:opacity-50"
              >
                {working ? "Saving…" : "Create"}
              </button>
            </div>
          </form>
        </div>
      ) : null}

      {/* Edit Household + Home Code Modal */}
      {editing ? (
        <div className="fixed inset-0 z-50 flex items-center justify-center bg-black/50 p-4">
          <div className="w-full max-w-md rounded-2xl bg-white p-5 shadow-xl space-y-5">
            <div className="flex items-center justify-between">
              <h2 className="text-lg font-semibold">Edit {editing.name}</h2>
              <button type="button" onClick={() => setEditing(null)}>
                <X className="size-5 text-slate-400" />
              </button>
            </div>

            <form onSubmit={saveHousehold} className="space-y-3">
              <div>
                <label className="block text-xs font-medium text-slate-600">Household name</label>
                <input
                  required
                  value={name}
                  onChange={(e) => setName(e.target.value)}
                  className="mt-1 w-full rounded-lg border border-slate-300 px-3 py-2 text-sm"
                />
              </div>
              <div>
                <label className="block text-xs font-medium text-slate-600">Slug</label>
                <input
                  required
                  value={slug}
                  onChange={(e) => setSlug(e.target.value)}
                  className="mt-1 w-full rounded-lg border border-slate-300 px-3 py-2 font-mono text-sm"
                />
              </div>
              <button
                type="submit"
                disabled={working}
                className="rounded-xl bg-slate-900 px-4 py-2 text-xs font-semibold text-white disabled:opacity-50"
              >
                Save household details
              </button>
            </form>

            <div className="border-t border-slate-200 pt-4 space-y-3">
              <h3 className="flex items-center gap-1.5 text-sm font-semibold text-slate-900">
                <KeyRound className="size-4" /> Home Gate Code
              </h3>
              <input
                value={pin}
                onChange={(e) => setPin(e.target.value.replace(/\D/g, "").slice(0, 6))}
                placeholder="4–6 digits (blank = generate)"
                className="pin-digits w-full rounded-lg border border-slate-300 px-3 py-2 text-sm"
              />
              <div className="flex gap-2">
                <button
                  type="button"
                  disabled={working}
                  onClick={() => void saveHomeCode()}
                  className="rounded-xl border border-slate-300 px-3.5 py-2 text-xs font-semibold text-slate-900 hover:bg-slate-50"
                >
                  {editing.gateCode ? "Update PIN" : "Create PIN"}
                </button>
                {editing.gateCode ? (
                  <button
                    type="button"
                    disabled={working}
                    onClick={() => void removeHomeCode()}
                    className="rounded-xl border border-red-200 px-3.5 py-2 text-xs font-semibold text-red-700 hover:bg-red-50"
                  >
                    Remove PIN
                  </button>
                ) : null}
              </div>
            </div>

            {modalError ? <p className="text-sm text-red-600">{modalError}</p> : null}
          </div>
        </div>
      ) : null}
    </div>
  );
}
