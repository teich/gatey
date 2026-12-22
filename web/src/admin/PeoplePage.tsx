import { useCallback, useEffect, useState, type FormEvent } from "react";
import { useOutletContext } from "react-router-dom";
import { KeyRound, Pencil, Plus, RotateCcw, Trash2, UserPlus, X } from "lucide-react";
import { apiFetch } from "../api/client";
import type { AccessPolicyOption } from "../api/generated/AccessPolicyOption";
import type { AdminPeopleResponse } from "../api/generated/AdminPeopleResponse";
import type { AdminPersonRow } from "../api/generated/AdminPersonRow";
import type { PhoneAccessInput } from "../api/generated/PhoneAccessInput";

export function PeoplePage() {
  const { refreshNonce } = useOutletContext<{ refreshNonce: number }>();
  const [data, setData] = useState<AdminPeopleResponse | null>(null);
  const [error, setError] = useState("");
  const [welcomeBanner, setWelcomeBanner] = useState("");

  // Add person modal
  const [addOpen, setAddOpen] = useState(false);
  const [policies, setPolicies] = useState<AccessPolicyOption[]>([]);
  const [addForm, setAddForm] = useState({
    firstName: "",
    lastName: "",
    username: "",
    email: "",
    householdId: "",
    policyId: "",
    phone: "",
    pin: "",
  });
  const [modalError, setModalError] = useState("");
  const [working, setWorking] = useState(false);

  // Edit profile modal (atomic: name, email, household, disabled, phones)
  const [editing, setEditing] = useState<AdminPersonRow | null>(null);
  const [editName, setEditName] = useState("");
  const [editEmail, setEditEmail] = useState("");
  const [editHouseholdId, setEditHouseholdId] = useState("");
  const [editDisabled, setEditDisabled] = useState(false);
  const [editPhones, setEditPhones] = useState<PhoneAccessInput[]>([]);

  // Assign unassigned UniFi person
  const [assigning, setAssigning] = useState<AdminPersonRow | null>(null);
  const [assignHouseholdId, setAssignHouseholdId] = useState("");
  const [assignAccountId, setAssignAccountId] = useState("");
  const [assignName, setAssignName] = useState("");
  const [assignUsername, setAssignUsername] = useState("");
  const [assignEmail, setAssignEmail] = useState("");

  const load = useCallback(async () => {
    try {
      const res = await apiFetch<AdminPeopleResponse>("/api/admin/people");
      setData(res);
      setError("");
    } catch (err) {
      setError(err instanceof Error ? err.message : "Could not load people.");
    }
  }, []);

  useEffect(() => {
    void load();
  }, [load, refreshNonce]);

  async function openAddModal() {
    setModalError("");
    setAddOpen(true);
    setAddForm({
      firstName: "",
      lastName: "",
      username: "",
      email: "",
      householdId: data?.households[0]?.id || "",
      policyId: "",
      phone: "",
      pin: "",
    });
    try {
      const res = await apiFetch<{ policies: AccessPolicyOption[] }>("/api/admin/policies");
      setPolicies(res.policies);
      if (res.policies[0]) setAddForm((f) => ({ ...f, policyId: res.policies[0].id }));
    } catch (err) {
      setModalError(err instanceof Error ? err.message : "Could not load UniFi policies.");
    }
  }

  async function submitAddPerson(e: FormEvent) {
    e.preventDefault();
    setWorking(true);
    setModalError("");
    try {
      const created = await apiFetch<{ personId: string; welcomeMessage: string }>("/api/admin/people", {
        method: "POST",
        body: JSON.stringify({
          firstName: addForm.firstName,
          lastName: addForm.lastName,
          username: addForm.username,
          email: addForm.email || null,
          householdId: addForm.householdId,
          policyId: addForm.policyId,
          phone: addForm.phone || null,
        }),
      });
      await apiFetch(`/api/admin/people/${encodeURIComponent(created.personId)}/access`, {
        method: "PUT",
        body: JSON.stringify({ policyId: addForm.policyId, pin: addForm.pin || null }),
      });
      setWelcomeBanner(created.welcomeMessage);
      setAddOpen(false);
      await load();
    } catch (err) {
      setModalError(err instanceof Error ? err.message : "Could not add person.");
    } finally {
      setWorking(false);
    }
  }

  function openEditModal(row: AdminPersonRow) {
    if (!row.link) return;
    setEditing(row);
    setEditName(row.link.accountName);
    setEditEmail(row.link.email || "");
    setEditHouseholdId(row.link.householdId || data?.households[0]?.id || "");
    setEditDisabled(row.link.disabled);
    setEditPhones(
      row.phones.map((p) => ({
        id: p.id,
        phoneE164: p.phoneE164,
        label: p.label,
        notes: p.notes,
        enabled: p.enabled,
        canOpen: p.canOpen,
        canHoldOpen: p.canHoldOpen,
      })),
    );
    setModalError("");
  }

  async function submitEditProfile(e: FormEvent) {
    e.preventDefault();
    if (!editing) return;
    setWorking(true);
    setModalError("");
    try {
      await apiFetch(`/api/admin/people/${encodeURIComponent(editing.unifi.id)}/profile`, {
        method: "PATCH",
        body: JSON.stringify({
          name: editName,
          email: editEmail || null,
          householdId: editHouseholdId,
          disabled: editDisabled,
          phones: editPhones,
        }),
      });
      setEditing(null);
      await load();
    } catch (err) {
      setModalError(err instanceof Error ? err.message : "Could not save profile.");
    } finally {
      setWorking(false);
    }
  }

  async function submitAssign(e: FormEvent) {
    e.preventDefault();
    if (!assigning) return;
    setWorking(true);
    setModalError("");
    try {
      const res = await apiFetch<{ welcomeMessage?: string }>(
        `/api/admin/people/${encodeURIComponent(assigning.unifi.id)}/assignment`,
        {
          method: "POST",
          body: JSON.stringify({
            householdId: assignHouseholdId,
            accountId: assignAccountId || null,
            name: assignAccountId ? null : assignName,
            username: assignAccountId ? null : assignUsername,
            email: assignAccountId ? null : assignEmail || null,
          }),
        },
      );
      if (res.welcomeMessage) setWelcomeBanner(res.welcomeMessage);
      setAssigning(null);
      await load();
    } catch (err) {
      setModalError(err instanceof Error ? err.message : "Could not assign person.");
    } finally {
      setWorking(false);
    }
  }

  async function resetPassword(personId: string, name: string) {
    if (!window.confirm(`Reset password for ${name}? Their active sessions will be signed out.`)) return;
    try {
      const res = await apiFetch<{ welcomeMessage: string }>(
        `/api/admin/people/${encodeURIComponent(personId)}/reset-password`,
        { method: "POST" },
      );
      setWelcomeBanner(res.welcomeMessage);
    } catch (err) {
      setError(err instanceof Error ? err.message : "Could not reset password.");
    }
  }

  async function replacePin(personId: string, name: string) {
    const pin = window.prompt(`Enter a 4–8 digit PIN for ${name}, or leave blank to generate one:`);
    if (pin === null) return;
    try {
      await apiFetch(`/api/admin/people/${encodeURIComponent(personId)}/replace-pin`, {
        method: "POST",
        body: JSON.stringify({ pin: pin.trim() || null }),
      });
      await load();
    } catch (err) {
      setError(err instanceof Error ? err.message : "Could not replace PIN.");
    }
  }

  async function toggleServiceAccount(personId: string, mark: boolean) {
    try {
      await apiFetch(`/api/admin/people/${encodeURIComponent(personId)}/service-account`, {
        method: mark ? "PUT" : "DELETE",
      });
      await load();
    } catch (err) {
      setError(err instanceof Error ? err.message : "Could not update service account.");
    }
  }

  return (
    <div className="space-y-5">
      <div className="flex flex-wrap items-end justify-between gap-4">
        <div>
          <p className="text-xs font-semibold tracking-wide text-slate-500 uppercase">Long-term access</p>
          <h1 className="mt-1 text-2xl font-semibold text-slate-900">People</h1>
        </div>
        <button
          type="button"
          onClick={() => void openAddModal()}
          className="inline-flex items-center gap-1.5 rounded-xl bg-slate-900 px-3.5 py-2 text-sm font-semibold text-white hover:bg-slate-800"
        >
          <UserPlus className="size-4" /> Add person
        </button>
      </div>

      {welcomeBanner ? (
        <div className="rounded-2xl border border-emerald-200 bg-emerald-50 p-4 space-y-2">
          <div className="flex items-center justify-between">
            <p className="text-sm font-semibold text-emerald-950">Welcome message (copy and send to resident)</p>
            <button type="button" onClick={() => setWelcomeBanner("")} className="text-emerald-700">
              <X className="size-4" />
            </button>
          </div>
          <pre className="overflow-x-auto whitespace-pre-wrap rounded-xl bg-white p-3 text-xs text-slate-800">
            {welcomeBanner}
          </pre>
          <button
            type="button"
            onClick={() => void navigator.clipboard.writeText(welcomeBanner)}
            className="rounded-lg bg-emerald-900 px-3 py-1.5 text-xs font-semibold text-white"
          >
            Copy welcome message
          </button>
        </div>
      ) : null}

      {error || data?.inventoryError ? (
        <p className="rounded-xl bg-amber-50 p-3 text-sm text-amber-900">{error || data?.inventoryError}</p>
      ) : null}

      <div className="overflow-x-auto rounded-2xl border border-slate-200 bg-white shadow-xs">
        <table className="w-full text-left text-sm">
          <thead className="border-b border-slate-200 bg-slate-50 text-xs font-semibold text-slate-500 uppercase">
            <tr>
              <th className="px-4 py-3">UniFi Person</th>
              <th className="px-4 py-3">Household</th>
              <th className="px-4 py-3">Gatey Account</th>
              <th className="px-4 py-3">PIN</th>
              <th className="px-4 py-3 text-right">Actions</th>
            </tr>
          </thead>
          <tbody className="divide-y divide-slate-200">
            {(data?.residents || []).map((row) => (
              <tr key={row.unifi.id} className="hover:bg-slate-50/70">
                <td className="px-4 py-3">
                  <p className="font-semibold text-slate-900">{row.unifi.name}</p>
                  <p className="text-xs text-slate-500">{row.unifi.status.toLowerCase()}</p>
                </td>
                <td className="px-4 py-3">
                  {row.link?.householdName ? (
                    <span className="rounded-full bg-emerald-100 px-2.5 py-0.5 text-xs font-medium text-emerald-800">
                      {row.link.householdName}
                    </span>
                  ) : (
                    <span className="rounded-full bg-amber-100 px-2.5 py-0.5 text-xs font-medium text-amber-800">
                      Unassigned
                    </span>
                  )}
                </td>
                <td className="px-4 py-3">
                  {row.link ? (
                    <div>
                      <p className="font-medium text-slate-900">
                        {row.link.accountName}{" "}
                        {row.link.disabled ? (
                          <span className="ml-1 rounded bg-red-100 px-1.5 py-0.5 text-[10px] font-semibold text-red-700">
                            DISABLED
                          </span>
                        ) : null}
                      </p>
                      <p className="text-xs text-slate-500">
                        @{row.link.username}
                        {row.link.email ? ` · ${row.link.email}` : ""}
                        {row.phones.length > 0 ? ` · ${row.phones.length} phone` : ""}
                      </p>
                    </div>
                  ) : (
                    <span className="text-slate-400">Not linked</span>
                  )}
                </td>
                <td className="px-4 py-3">
                  {row.link?.personalPin ? (
                    <span className="pin-digits font-semibold text-slate-900">{row.link.personalPin}</span>
                  ) : (
                    <span className="text-xs text-slate-500">{row.unifi.hasPin ? "PIN assigned" : "No PIN"}</span>
                  )}
                </td>
                <td className="px-4 py-3 text-right">
                  <div className="inline-flex flex-wrap justify-end gap-1.5">
                    {row.link ? (
                      <>
                        <button
                          type="button"
                          onClick={() => openEditModal(row)}
                          className="inline-flex items-center gap-1 rounded-lg border border-slate-200 px-2.5 py-1.5 text-xs font-medium text-slate-700 hover:bg-slate-100"
                        >
                          <Pencil className="size-3.5" /> Edit
                        </button>
                        <button
                          type="button"
                          onClick={() => void replacePin(row.unifi.id, row.unifi.name)}
                          className="inline-flex items-center gap-1 rounded-lg border border-slate-200 px-2.5 py-1.5 text-xs font-medium text-slate-700 hover:bg-slate-100"
                        >
                          <KeyRound className="size-3.5" /> PIN
                        </button>
                        <button
                          type="button"
                          onClick={() => void resetPassword(row.unifi.id, row.link!.accountName)}
                          className="inline-flex items-center gap-1 rounded-lg border border-slate-200 px-2.5 py-1.5 text-xs font-medium text-slate-700 hover:bg-slate-100"
                        >
                          <RotateCcw className="size-3.5" /> Reset login
                        </button>
                      </>
                    ) : (
                      <>
                        <button
                          type="button"
                          onClick={() => {
                            setAssigning(row);
                            setAssignHouseholdId(data?.households[0]?.id || "");
                            setAssignAccountId("");
                            setAssignName(row.unifi.name);
                            setAssignUsername(row.unifi.name.toLowerCase().replace(/[^a-z0-9]/g, "").slice(0, 24));
                            setAssignEmail("");
                            setModalError("");
                          }}
                          className="rounded-lg bg-slate-900 px-2.5 py-1.5 text-xs font-semibold text-white"
                        >
                          Assign
                        </button>
                        <button
                          type="button"
                          onClick={() => void toggleServiceAccount(row.unifi.id, true)}
                          className="rounded-lg border border-slate-200 px-2.5 py-1.5 text-xs font-medium text-slate-600 hover:bg-slate-100"
                        >
                          Service acct
                        </button>
                      </>
                    )}
                  </div>
                </td>
              </tr>
            ))}
          </tbody>
        </table>
      </div>

      {(data?.serviceAccounts.length || 0) > 0 ? (
        <section className="rounded-2xl border border-slate-200 bg-white p-4 shadow-xs">
          <h2 className="text-sm font-semibold text-slate-900">Service Accounts</h2>
          <div className="mt-2 divide-y divide-slate-100">
            {data!.serviceAccounts.map((sa) => (
              <div key={sa.id} className="flex items-center justify-between py-2 text-sm">
                <span>{sa.name}</span>
                <button
                  type="button"
                  onClick={() => void toggleServiceAccount(sa.id, false)}
                  className="text-xs font-medium text-slate-600 hover:text-slate-900"
                >
                  Restore to People
                </button>
              </div>
            ))}
          </div>
        </section>
      ) : null}

      {/* Add Person Modal */}
      {addOpen ? (
        <div className="fixed inset-0 z-50 flex items-center justify-center bg-black/50 p-4">
          <form
            onSubmit={submitAddPerson}
            className="max-h-[90dvh] w-full max-w-lg overflow-y-auto rounded-2xl bg-white p-5 shadow-xl space-y-3"
          >
            <div className="flex items-center justify-between">
              <h2 className="text-lg font-semibold">Add resident</h2>
              <button type="button" onClick={() => setAddOpen(false)}>
                <X className="size-5 text-slate-400" />
              </button>
            </div>
            <div className="grid grid-cols-2 gap-3">
              <div>
                <label className="block text-xs font-medium text-slate-600">First name</label>
                <input
                  required
                  value={addForm.firstName}
                  onChange={(e) => setAddForm({ ...addForm, firstName: e.target.value })}
                  className="mt-1 w-full rounded-lg border border-slate-300 px-3 py-2 text-sm"
                />
              </div>
              <div>
                <label className="block text-xs font-medium text-slate-600">Last name</label>
                <input
                  required
                  value={addForm.lastName}
                  onChange={(e) => setAddForm({ ...addForm, lastName: e.target.value })}
                  className="mt-1 w-full rounded-lg border border-slate-300 px-3 py-2 text-sm"
                />
              </div>
            </div>
            <div className="grid grid-cols-2 gap-3">
              <div>
                <label className="block text-xs font-medium text-slate-600">Username</label>
                <input
                  required
                  value={addForm.username}
                  onChange={(e) => setAddForm({ ...addForm, username: e.target.value })}
                  className="mt-1 w-full rounded-lg border border-slate-300 px-3 py-2 text-sm"
                />
              </div>
              <div>
                <label className="block text-xs font-medium text-slate-600">Email (optional)</label>
                <input
                  type="email"
                  value={addForm.email}
                  onChange={(e) => setAddForm({ ...addForm, email: e.target.value })}
                  className="mt-1 w-full rounded-lg border border-slate-300 px-3 py-2 text-sm"
                />
              </div>
            </div>
            <div className="grid grid-cols-2 gap-3">
              <div>
                <label className="block text-xs font-medium text-slate-600">Household</label>
                <select
                  required
                  value={addForm.householdId}
                  onChange={(e) => setAddForm({ ...addForm, householdId: e.target.value })}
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
                <label className="block text-xs font-medium text-slate-600">UniFi Access Policy</label>
                <select
                  required
                  value={addForm.policyId}
                  onChange={(e) => setAddForm({ ...addForm, policyId: e.target.value })}
                  className="mt-1 w-full rounded-lg border border-slate-300 px-3 py-2 text-sm"
                >
                  {policies.map((p) => (
                    <option key={p.id} value={p.id}>
                      {p.name}
                    </option>
                  ))}
                </select>
              </div>
            </div>
            <div className="grid grid-cols-2 gap-3">
              <div>
                <label className="block text-xs font-medium text-slate-600">Phone E.164 (optional)</label>
                <input
                  placeholder="+17075551234"
                  value={addForm.phone}
                  onChange={(e) => setAddForm({ ...addForm, phone: e.target.value })}
                  className="mt-1 w-full rounded-lg border border-slate-300 px-3 py-2 text-sm"
                />
              </div>
              <div>
                <label className="block text-xs font-medium text-slate-600">Personal PIN (optional)</label>
                <input
                  placeholder="4–8 digits"
                  value={addForm.pin}
                  onChange={(e) => setAddForm({ ...addForm, pin: e.target.value.replace(/\D/g, "").slice(0, 8) })}
                  className="mt-1 w-full rounded-lg border border-slate-300 px-3 py-2 text-sm"
                />
              </div>
            </div>
            {modalError ? <p className="text-sm text-red-600">{modalError}</p> : null}
            <div className="flex justify-end gap-2 pt-2">
              <button type="button" onClick={() => setAddOpen(false)} className="rounded-xl px-4 py-2 text-sm">
                Cancel
              </button>
              <button
                type="submit"
                disabled={working}
                className="rounded-xl bg-slate-900 px-4 py-2 text-sm font-semibold text-white disabled:opacity-50"
              >
                {working ? "Creating…" : "Create resident"}
              </button>
            </div>
          </form>
        </div>
      ) : null}

      {/* Atomic Edit Person Profile Modal */}
      {editing ? (
        <div className="fixed inset-0 z-50 flex items-center justify-center bg-black/50 p-4">
          <form
            onSubmit={submitEditProfile}
            className="max-h-[90dvh] w-full max-w-lg overflow-y-auto rounded-2xl bg-white p-5 shadow-xl space-y-4"
          >
            <div className="flex items-center justify-between">
              <h2 className="text-lg font-semibold">Edit {editing.unifi.name}</h2>
              <button type="button" onClick={() => setEditing(null)}>
                <X className="size-5 text-slate-400" />
              </button>
            </div>
            <div className="grid grid-cols-2 gap-3">
              <div>
                <label className="block text-xs font-medium text-slate-600">Name</label>
                <input
                  required
                  value={editName}
                  onChange={(e) => setEditName(e.target.value)}
                  className="mt-1 w-full rounded-lg border border-slate-300 px-3 py-2 text-sm"
                />
              </div>
              <div>
                <label className="block text-xs font-medium text-slate-600">Email (optional)</label>
                <input
                  type="email"
                  value={editEmail}
                  onChange={(e) => setEditEmail(e.target.value)}
                  className="mt-1 w-full rounded-lg border border-slate-300 px-3 py-2 text-sm"
                />
              </div>
            </div>
            <div>
              <label className="block text-xs font-medium text-slate-600">Household</label>
              <select
                value={editHouseholdId}
                onChange={(e) => setEditHouseholdId(e.target.value)}
                className="mt-1 w-full rounded-lg border border-slate-300 px-3 py-2 text-sm"
              >
                {(data?.households || []).map((h) => (
                  <option key={h.id} value={h.id}>
                    {h.name}
                  </option>
                ))}
              </select>
            </div>
            <label className="flex items-center gap-2 rounded-xl border border-red-200 bg-red-50/60 px-3 py-2 text-xs font-medium text-red-900">
              <input
                type="checkbox"
                checked={editDisabled}
                onChange={(e) => setEditDisabled(e.target.checked)}
              />
              Disable account (immediately revokes Web, Twilio call-to-open, and iPhone Shortcut access)
            </label>

            <div className="space-y-2 border-t border-slate-200 pt-3">
              <div className="flex items-center justify-between">
                <h3 className="text-xs font-semibold tracking-wide text-slate-500 uppercase">Call-to-Open Phones</h3>
                <button
                  type="button"
                  onClick={() =>
                    setEditPhones([
                      ...editPhones,
                      {
                        id: null,
                        phoneE164: "",
                        label: "Mobile",
                        notes: "",
                        enabled: true,
                        canOpen: true,
                        canHoldOpen: false,
                      },
                    ])
                  }
                  className="inline-flex items-center gap-1 text-xs font-semibold text-slate-700 hover:text-slate-900"
                >
                  <Plus className="size-3.5" /> Add phone
                </button>
              </div>
              {editPhones.map((ph, idx) => (
                <div key={idx} className="space-y-2 rounded-xl border border-slate-200 p-3">
                  <div className="flex gap-2">
                    <input
                      required
                      placeholder="+17075551234"
                      value={ph.phoneE164}
                      onChange={(e) => {
                        const next = [...editPhones];
                        next[idx] = { ...ph, phoneE164: e.target.value };
                        setEditPhones(next);
                      }}
                      className="flex-1 rounded-lg border border-slate-300 px-2.5 py-1.5 text-sm"
                    />
                    <input
                      required
                      placeholder="Label"
                      value={ph.label}
                      onChange={(e) => {
                        const next = [...editPhones];
                        next[idx] = { ...ph, label: e.target.value };
                        setEditPhones(next);
                      }}
                      className="w-28 rounded-lg border border-slate-300 px-2.5 py-1.5 text-sm"
                    />
                    <button
                      type="button"
                      onClick={() => setEditPhones(editPhones.filter((_, i) => i !== idx))}
                      className="text-red-600"
                    >
                      <Trash2 className="size-4" />
                    </button>
                  </div>
                  <div className="flex gap-4 text-xs text-slate-600">
                    <label className="flex items-center gap-1">
                      <input
                        type="checkbox"
                        checked={ph.enabled}
                        onChange={(e) => {
                          const next = [...editPhones];
                          next[idx] = { ...ph, enabled: e.target.checked };
                          setEditPhones(next);
                        }}
                      />
                      Enabled
                    </label>
                    <label className="flex items-center gap-1">
                      <input
                        type="checkbox"
                        checked={ph.canOpen}
                        onChange={(e) => {
                          const next = [...editPhones];
                          next[idx] = { ...ph, canOpen: e.target.checked };
                          setEditPhones(next);
                        }}
                      />
                      Can open
                    </label>
                    <label className="flex items-center gap-1">
                      <input
                        type="checkbox"
                        checked={ph.canHoldOpen}
                        onChange={(e) => {
                          const next = [...editPhones];
                          next[idx] = { ...ph, canHoldOpen: e.target.checked };
                          setEditPhones(next);
                        }}
                      />
                      Can hold open
                    </label>
                  </div>
                </div>
              ))}
            </div>

            {modalError ? <p className="text-sm text-red-600">{modalError}</p> : null}
            <div className="flex justify-end gap-2">
              <button type="button" onClick={() => setEditing(null)} className="rounded-xl px-4 py-2 text-sm">
                Cancel
              </button>
              <button
                type="submit"
                disabled={working}
                className="rounded-xl bg-slate-900 px-4 py-2 text-sm font-semibold text-white disabled:opacity-50"
              >
                {working ? "Saving…" : "Save changes"}
              </button>
            </div>
          </form>
        </div>
      ) : null}

      {/* Assign Unassigned UniFi Person Modal */}
      {assigning ? (
        <div className="fixed inset-0 z-50 flex items-center justify-center bg-black/50 p-4">
          <form onSubmit={submitAssign} className="w-full max-w-md rounded-2xl bg-white p-5 shadow-xl space-y-3">
            <div className="flex items-center justify-between">
              <h2 className="text-lg font-semibold">Assign {assigning.unifi.name}</h2>
              <button type="button" onClick={() => setAssigning(null)}>
                <X className="size-5 text-slate-400" />
              </button>
            </div>
            <div>
              <label className="block text-xs font-medium text-slate-600">Household</label>
              <select
                required
                value={assignHouseholdId}
                onChange={(e) => setAssignHouseholdId(e.target.value)}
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
              <label className="block text-xs font-medium text-slate-600">Link existing account (optional)</label>
              <select
                value={assignAccountId}
                onChange={(e) => setAssignAccountId(e.target.value)}
                className="mt-1 w-full rounded-lg border border-slate-300 px-3 py-2 text-sm"
              >
                <option value="">Create new Gatey account</option>
                {(data?.assignableAccounts || []).map((a) => (
                  <option key={a.id} value={a.id}>
                    {a.name} (@{a.username})
                  </option>
                ))}
              </select>
            </div>
            {!assignAccountId ? (
              <>
                <div>
                  <label className="block text-xs font-medium text-slate-600">Account name</label>
                  <input
                    required
                    value={assignName}
                    onChange={(e) => setAssignName(e.target.value)}
                    className="mt-1 w-full rounded-lg border border-slate-300 px-3 py-2 text-sm"
                  />
                </div>
                <div>
                  <label className="block text-xs font-medium text-slate-600">Username</label>
                  <input
                    required
                    value={assignUsername}
                    onChange={(e) => setAssignUsername(e.target.value)}
                    className="mt-1 w-full rounded-lg border border-slate-300 px-3 py-2 text-sm"
                  />
                </div>
                <div>
                  <label className="block text-xs font-medium text-slate-600">Email (optional)</label>
                  <input
                    type="email"
                    value={assignEmail}
                    onChange={(e) => setAssignEmail(e.target.value)}
                    className="mt-1 w-full rounded-lg border border-slate-300 px-3 py-2 text-sm"
                  />
                </div>
              </>
            ) : null}
            {modalError ? <p className="text-sm text-red-600">{modalError}</p> : null}
            <div className="flex justify-end gap-2">
              <button type="button" onClick={() => setAssigning(null)} className="rounded-xl px-4 py-2 text-sm">
                Cancel
              </button>
              <button
                type="submit"
                disabled={working}
                className="rounded-xl bg-slate-900 px-4 py-2 text-sm font-semibold text-white disabled:opacity-50"
              >
                {working ? "Saving…" : "Assign"}
              </button>
            </div>
          </form>
        </div>
      ) : null}
    </div>
  );
}
