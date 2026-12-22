import { useMemo, useState, type FormEvent } from "react";
import { Check, ChevronDown, Copy, Plus, Share2, Trash2, X } from "lucide-react";
import { apiFetch } from "../api/client";
import type { GateCodeWithUsage } from "../api/generated/GateCodeWithUsage";
import { useAuth } from "../auth/AuthContext";
import {
  dateFromLocalInput,
  dateTimeInputValue,
  endOfDay,
  formatDateTime,
  spacedPin,
} from "../lib/datetime";
import { useResident } from "./ResidentLayout";

type TempState = "active" | "upcoming" | "expired" | "cancelled";

function classifyTemp(code: GateCodeWithUsage, nowMs: number): TempState {
  // Single source of truth: server's `disabledAt` field (compile-time checked by ts-rs!)
  if (code.disabledAt) return "cancelled";
  if (new Date(code.startsAt).getTime() > nowMs) return "upcoming";
  if (code.endsAt && new Date(code.endsAt).getTime() < nowMs) return "expired";
  return "active";
}

export function CodesPage() {
  const { me } = useAuth();
  const tz = me?.timeZone || "America/Los_Angeles";
  const siteName = me?.siteName || "Gatey";
  const householdName = me?.user.householdName || "Household";
  const { codes, codesReady, codesError, refreshCodes, now } = useResident();

  const [copiedId, setCopiedId] = useState<string | null>(null);
  const [pastOpen, setPastOpen] = useState(false);
  const [busyId, setBusyId] = useState<string | null>(null);
  const [actionError, setActionError] = useState("");

  // Create guest code dialog
  const [guestOpen, setGuestOpen] = useState(false);
  const [guestLabel, setGuestLabel] = useState("");
  const [guestDuration, setGuestDuration] = useState<"today" | "week" | "custom">("today");
  const [customStart, setCustomStart] = useState("");
  const [customEnd, setCustomEnd] = useState("");
  const [guestSubmitting, setGuestSubmitting] = useState(false);
  const [guestError, setGuestError] = useState("");

  // Permanent (home / ongoing) dialog
  const [permMode, setPermMode] = useState<"home" | "ongoing" | null>(null);
  const [permTargetId, setPermTargetId] = useState("");
  const [permLabel, setPermLabel] = useState("");
  const [permPin, setPermPin] = useState("");
  const [permSubmitting, setPermSubmitting] = useState(false);
  const [permError, setPermError] = useState("");

  const homeCode = useMemo(() => codes.find((c) => c.kind === "home" && !c.disabledAt), [codes]);
  const ongoingCodes = useMemo(() => codes.filter((c) => c.kind === "ongoing" && !c.disabledAt), [codes]);
  const personalCodes = useMemo(() => {
    const managedPins = new Set([homeCode?.pin, ...ongoingCodes.map((c) => c.pin)].filter(Boolean));
    return (me?.storedPermanentCodes || []).filter((c) => !managedPins.has(c.pin));
  }, [homeCode, me?.storedPermanentCodes, ongoingCodes]);

  const grouped = useMemo(() => {
    const active: GateCodeWithUsage[] = [];
    const upcoming: GateCodeWithUsage[] = [];
    const past: GateCodeWithUsage[] = [];
    for (const code of codes.filter((c) => c.kind === "temporary")) {
      const st = classifyTemp(code, now);
      if (st === "active") active.push(code);
      else if (st === "upcoming") upcoming.push(code);
      else past.push(code);
    }
    return { active, upcoming, past };
  }, [codes, now]);

  async function copyPin(id: string, pin: string) {
    await navigator.clipboard.writeText(pin);
    setCopiedId(id);
    window.setTimeout(() => setCopiedId((cur) => (cur === id ? null : cur)), 2000);
  }

  async function shareCode(code: GateCodeWithUsage) {
    const endLabel = code.endsAt
      ? `Works until ${formatDateTime(code.endsAt, { month: "short", day: "numeric", hour: "numeric", minute: "2-digit" }, tz)}.`
      : "";
    const message = `${code.label}'s ${siteName} code is ${spacedPin(code.pin)}. ${endLabel}`.trim();
    if (navigator.share) {
      try {
        await navigator.share({ title: `${siteName} code`, text: message });
        return;
      } catch {
        // dismissed
      }
    }
    await copyPin(code.id, message);
  }

  async function disableCode(code: GateCodeWithUsage) {
    if (!window.confirm(`Disable "${code.label}" (${spacedPin(code.pin)})? It will stop working immediately.`)) return;
    setBusyId(code.id);
    setActionError("");
    try {
      await apiFetch(`/api/gate-codes/${encodeURIComponent(code.id)}`, { method: "DELETE" });
      await refreshCodes();
    } catch (err) {
      setActionError(err instanceof Error ? err.message : "Could not disable code.");
    } finally {
      setBusyId(null);
    }
  }

  function openGuestModal() {
    const cur = new Date();
    setGuestLabel("");
    setGuestDuration("today");
    setCustomStart(dateTimeInputValue(cur, tz));
    setCustomEnd(dateTimeInputValue(endOfDay(tz, cur), tz));
    setGuestError("");
    setGuestOpen(true);
  }

  async function submitGuest(e: FormEvent) {
    e.preventDefault();
    const cur = new Date();
    let startsAt = cur;
    let endsAt = endOfDay(tz, cur);
    if (guestDuration === "week") endsAt = endOfDay(tz, cur, 6);
    if (guestDuration === "custom") {
      startsAt = dateFromLocalInput(customStart, tz);
      endsAt = dateFromLocalInput(customEnd, tz);
      if (Number.isNaN(startsAt.valueOf()) || Number.isNaN(endsAt.valueOf()) || endsAt <= startsAt) {
        setGuestError("Choose a valid start and end time.");
        return;
      }
    }
    setGuestSubmitting(true);
    setGuestError("");
    try {
      await apiFetch("/api/gate-codes", {
        method: "POST",
        body: JSON.stringify({
          label: guestLabel.trim() || "Guest",
          kind: "temporary",
          startsAt: startsAt.toISOString(),
          endsAt: endsAt.toISOString(),
        }),
      });
      await refreshCodes();
      setGuestOpen(false);
    } catch (err) {
      setGuestError(err instanceof Error ? err.message : "Could not create guest code.");
    } finally {
      setGuestSubmitting(false);
    }
  }

  function openHomeModal() {
    setPermMode("home");
    setPermTargetId(homeCode?.id || "");
    setPermLabel(`${householdName} gate code`);
    setPermPin(homeCode?.pin || "");
    setPermError("");
  }

  function openOngoingModal() {
    setPermMode("ongoing");
    setPermTargetId("");
    setPermLabel("");
    setPermPin("");
    setPermError("");
  }

  async function submitPermanent(e: FormEvent) {
    e.preventDefault();
    if (!/^\d{4,6}$/.test(permPin.trim())) {
      setPermError("Use a 4 to 6 digit gate code.");
      return;
    }
    if (permMode === "ongoing" && !permLabel.trim()) {
      setPermError("Enter a name for this code.");
      return;
    }
    setPermSubmitting(true);
    setPermError("");
    try {
      if (permMode === "home" && permTargetId) {
        await apiFetch(`/api/gate-codes/${encodeURIComponent(permTargetId)}`, {
          method: "PATCH",
          body: JSON.stringify({ label: `${householdName} gate code`, pin: permPin.trim() }),
        });
      } else {
        await apiFetch("/api/gate-codes", {
          method: "POST",
          body: JSON.stringify({
            label: permMode === "home" ? `${householdName} gate code` : permLabel.trim(),
            kind: permMode,
            pin: permPin.trim(),
          }),
        });
      }
      await refreshCodes();
      setPermMode(null);
    } catch (err) {
      setPermError(err instanceof Error ? err.message : "Could not save gate code.");
    } finally {
      setPermSubmitting(false);
    }
  }

  return (
    <div className="space-y-5">
      {codesError || actionError ? (
        <p role="alert" className="rounded-xl bg-red-50 px-3 py-2 text-sm text-red-700">
          {codesError || actionError}
        </p>
      ) : null}

      {/* Household home code */}
      <section className="rounded-2xl border border-slate-200 bg-white p-4 shadow-xs">
        <div className="flex items-center justify-between">
          <div>
            <p className="text-xs font-semibold tracking-wide text-slate-500 uppercase">Home Code</p>
            <p className="pin-digits mt-1 text-3xl font-bold text-slate-900">
              {homeCode ? spacedPin(homeCode.pin) : "Not set"}
            </p>
            {homeCode ? (
              <p className="mt-1 text-xs text-slate-500">
                {homeCode.useCount} uses in {homeCode.usageWindowDays} days
              </p>
            ) : null}
          </div>
          <div className="flex gap-2">
            {homeCode ? (
              <button
                type="button"
                onClick={() => void copyPin(homeCode.id, homeCode.pin)}
                className="rounded-xl border border-slate-200 p-2.5 text-slate-700 hover:bg-slate-50"
                aria-label="Copy home code"
              >
                {copiedId === homeCode.id ? <Check className="size-4 text-emerald-600" /> : <Copy className="size-4" />}
              </button>
            ) : null}
            <button
              type="button"
              onClick={openHomeModal}
              className="rounded-xl bg-slate-900 px-3.5 py-2 text-xs font-semibold text-white hover:bg-slate-800"
            >
              {homeCode ? "Change" : "Set code"}
            </button>
          </div>
        </div>
      </section>

      {/* Guest Codes */}
      <section className="space-y-2.5">
        <div className="flex items-center justify-between">
          <h2 className="text-sm font-semibold text-slate-900">Guest Codes</h2>
          <button
            type="button"
            onClick={openGuestModal}
            className="inline-flex items-center gap-1 rounded-xl bg-slate-900 px-3 py-1.5 text-xs font-semibold text-white hover:bg-slate-800"
          >
            <Plus className="size-3.5" /> New guest code
          </button>
        </div>

        {!codesReady ? (
          <p className="text-sm text-slate-500">Loading codes…</p>
        ) : grouped.active.length === 0 && grouped.upcoming.length === 0 ? (
          <div className="rounded-2xl border border-dashed border-slate-300 bg-white p-5 text-center text-sm text-slate-500">
            No active guest codes. Create one for deliveries or visitors.
          </div>
        ) : (
          <div className="space-y-2">
            {[...grouped.active, ...grouped.upcoming].map((code) => {
              const st = classifyTemp(code, now);
              return (
                <div
                  key={code.id}
                  className="flex items-center justify-between gap-3 rounded-2xl border border-slate-200 bg-white p-4 shadow-xs"
                >
                  <div>
                    <div className="flex items-center gap-2">
                      <span className="font-semibold text-slate-900">{code.label}</span>
                      <span
                        className={`rounded-full px-2 py-0.5 text-[11px] font-medium ${
                          st === "active" ? "bg-emerald-100 text-emerald-800" : "bg-amber-100 text-amber-800"
                        }`}
                      >
                        {st === "active" ? "Active" : "Upcoming"}
                      </span>
                    </div>
                    <p className="pin-digits mt-1 text-2xl font-bold text-slate-900">{spacedPin(code.pin)}</p>
                    <p className="mt-1 text-xs text-slate-500">
                      {st === "upcoming"
                        ? `Starts ${formatDateTime(code.startsAt, { month: "short", day: "numeric", hour: "numeric", minute: "2-digit" }, tz)}`
                        : code.endsAt
                          ? `Ends ${formatDateTime(code.endsAt, { month: "short", day: "numeric", hour: "numeric", minute: "2-digit" }, tz)}`
                          : "Temporary"}
                    </p>
                  </div>
                  <div className="flex items-center gap-1.5">
                    <button
                      type="button"
                      onClick={() => void shareCode(code)}
                      className="rounded-xl border border-slate-200 p-2 text-slate-700 hover:bg-slate-50"
                      aria-label={`Share ${code.label}`}
                    >
                      <Share2 className="size-4" />
                    </button>
                    <button
                      type="button"
                      onClick={() => void copyPin(code.id, code.pin)}
                      className="rounded-xl border border-slate-200 p-2 text-slate-700 hover:bg-slate-50"
                      aria-label={`Copy ${code.label}`}
                    >
                      {copiedId === code.id ? <Check className="size-4 text-emerald-600" /> : <Copy className="size-4" />}
                    </button>
                    <button
                      type="button"
                      disabled={busyId === code.id}
                      onClick={() => void disableCode(code)}
                      className="rounded-xl border border-red-200 p-2 text-red-600 hover:bg-red-50 disabled:opacity-50"
                      aria-label={`Cancel ${code.label}`}
                    >
                      <Trash2 className="size-4" />
                    </button>
                  </div>
                </div>
              );
            })}
          </div>
        )}

        {grouped.past.length > 0 ? (
          <div>
            <button
              type="button"
              onClick={() => setPastOpen((v) => !v)}
              className="flex items-center gap-1 text-xs font-medium text-slate-500 hover:text-slate-800"
            >
              <ChevronDown className={`size-4 transition ${pastOpen ? "rotate-180" : ""}`} />
              Past & cancelled ({grouped.past.length})
            </button>
            {pastOpen ? (
              <div className="mt-2 space-y-2">
                {grouped.past.map((code) => {
                  const st = classifyTemp(code, now);
                  return (
                    <div
                      key={code.id}
                      className="flex items-center justify-between rounded-xl border border-slate-200 bg-slate-100/70 px-4 py-3 text-slate-500"
                    >
                      <div>
                        <p className="text-sm font-medium text-slate-700">{code.label}</p>
                        <p className="text-xs">
                          {st === "cancelled"
                            ? `Cancelled ${formatDateTime(code.disabledAt!, { month: "short", day: "numeric", hour: "numeric", minute: "2-digit" }, tz)}`
                            : `Ended ${code.endsAt ? formatDateTime(code.endsAt, { month: "short", day: "numeric" }, tz) : ""}`}
                        </p>
                      </div>
                      <span className="pin-digits text-sm font-semibold line-through">{spacedPin(code.pin)}</span>
                    </div>
                  );
                })}
              </div>
            ) : null}
          </div>
        ) : null}
      </section>

      {/* Ongoing & Personal Codes */}
      <section className="space-y-2.5">
        <div className="flex items-center justify-between">
          <h2 className="text-sm font-semibold text-slate-900">Ongoing & Personal Codes</h2>
          <button
            type="button"
            onClick={openOngoingModal}
            className="inline-flex items-center gap-1 rounded-xl border border-slate-300 px-3 py-1.5 text-xs font-semibold text-slate-800 hover:bg-slate-50"
          >
            <Plus className="size-3.5" /> Add ongoing
          </button>
        </div>

        <div className="space-y-2">
          {ongoingCodes.map((code) => (
            <div
              key={code.id}
              className="flex items-center justify-between rounded-2xl border border-slate-200 bg-white p-4 shadow-xs"
            >
              <div>
                <p className="font-semibold text-slate-900">{code.label}</p>
                <p className="pin-digits mt-0.5 text-xl font-bold text-slate-900">{spacedPin(code.pin)}</p>
                <p className="mt-0.5 text-xs text-slate-500">
                  {code.useCount} uses in {code.usageWindowDays} days
                </p>
              </div>
              <div className="flex items-center gap-1.5">
                <button
                  type="button"
                  onClick={() => void copyPin(code.id, code.pin)}
                  className="rounded-xl border border-slate-200 p-2 text-slate-700 hover:bg-slate-50"
                >
                  {copiedId === code.id ? <Check className="size-4 text-emerald-600" /> : <Copy className="size-4" />}
                </button>
                <button
                  type="button"
                  disabled={busyId === code.id}
                  onClick={() => void disableCode(code)}
                  className="rounded-xl border border-red-200 p-2 text-red-600 hover:bg-red-50 disabled:opacity-50"
                >
                  <Trash2 className="size-4" />
                </button>
              </div>
            </div>
          ))}
          {personalCodes.map((code) => (
            <div
              key={code.id}
              className="flex items-center justify-between rounded-2xl border border-slate-200 bg-white p-4 shadow-xs"
            >
              <div>
                <p className="font-semibold text-slate-900">{code.label}</p>
                <p className="pin-digits mt-0.5 text-xl font-bold text-slate-900">{spacedPin(code.pin)}</p>
                <p className="mt-0.5 text-xs text-slate-500">Personal resident PIN</p>
              </div>
              <button
                type="button"
                onClick={() => void copyPin(code.id, code.pin)}
                className="rounded-xl border border-slate-200 p-2 text-slate-700 hover:bg-slate-50"
              >
                {copiedId === code.id ? <Check className="size-4 text-emerald-600" /> : <Copy className="size-4" />}
              </button>
            </div>
          ))}
        </div>
      </section>

      {/* Create Guest Code Modal */}
      {guestOpen ? (
        <div className="fixed inset-0 z-50 flex items-end justify-center bg-black/50 p-4 sm:items-center">
          <form onSubmit={submitGuest} className="w-full max-w-md rounded-2xl bg-white p-5 shadow-xl">
            <div className="flex items-center justify-between">
              <h3 className="text-lg font-semibold text-slate-900">New guest code</h3>
              <button type="button" onClick={() => setGuestOpen(false)} className="text-slate-400">
                <X className="size-5" />
              </button>
            </div>
            <div className="mt-4 space-y-3">
              <div>
                <label className="block text-xs font-medium text-slate-600">Who is this for?</label>
                <input
                  type="text"
                  required
                  placeholder="Plumber, Friend, Delivery"
                  value={guestLabel}
                  onChange={(e) => setGuestLabel(e.target.value)}
                  className="mt-1 w-full rounded-lg border border-slate-300 px-3 py-2 text-sm"
                />
              </div>
              <div className="flex gap-2">
                {(
                  [
                    ["today", "Rest of today"],
                    ["week", "7 days"],
                    ["custom", "Custom"],
                  ] as const
                ).map(([val, text]) => (
                  <button
                    key={val}
                    type="button"
                    onClick={() => setGuestDuration(val)}
                    className={`flex-1 rounded-xl border px-2 py-2 text-xs font-medium ${
                      guestDuration === val ? "border-slate-900 bg-slate-900 text-white" : "border-slate-200 text-slate-700"
                    }`}
                  >
                    {text}
                  </button>
                ))}
              </div>
              {guestDuration === "custom" ? (
                <div className="grid grid-cols-1 gap-2 sm:grid-cols-2">
                  <div>
                    <label className="block text-xs font-medium text-slate-600">Starts</label>
                    <input
                      type="datetime-local"
                      required
                      value={customStart}
                      onChange={(e) => setCustomStart(e.target.value)}
                      className="mt-1 w-full rounded-lg border border-slate-300 px-2 py-1.5 text-xs"
                    />
                  </div>
                  <div>
                    <label className="block text-xs font-medium text-slate-600">Ends</label>
                    <input
                      type="datetime-local"
                      required
                      value={customEnd}
                      onChange={(e) => setCustomEnd(e.target.value)}
                      className="mt-1 w-full rounded-lg border border-slate-300 px-2 py-1.5 text-xs"
                    />
                  </div>
                </div>
              ) : null}
              {guestError ? <p className="text-sm text-red-600">{guestError}</p> : null}
            </div>
            <div className="mt-5 flex justify-end gap-2">
              <button
                type="button"
                onClick={() => setGuestOpen(false)}
                className="rounded-xl px-4 py-2 text-sm text-slate-600 hover:bg-slate-100"
              >
                Cancel
              </button>
              <button
                type="submit"
                disabled={guestSubmitting}
                className="rounded-xl bg-slate-900 px-4 py-2 text-sm font-semibold text-white hover:bg-slate-800 disabled:opacity-50"
              >
                {guestSubmitting ? "Creating…" : "Create code"}
              </button>
            </div>
          </form>
        </div>
      ) : null}

      {/* Home / Ongoing Code Modal */}
      {permMode ? (
        <div className="fixed inset-0 z-50 flex items-end justify-center bg-black/50 p-4 sm:items-center">
          <form onSubmit={submitPermanent} className="w-full max-w-md rounded-2xl bg-white p-5 shadow-xl">
            <div className="flex items-center justify-between">
              <h3 className="text-lg font-semibold text-slate-900">
                {permMode === "home" ? "Household gate code" : "Add ongoing code"}
              </h3>
              <button type="button" onClick={() => setPermMode(null)} className="text-slate-400">
                <X className="size-5" />
              </button>
            </div>
            <div className="mt-4 space-y-3">
              {permMode === "ongoing" ? (
                <div>
                  <label className="block text-xs font-medium text-slate-600">Name</label>
                  <input
                    type="text"
                    required
                    placeholder="Gardener, Cleaner"
                    value={permLabel}
                    onChange={(e) => setPermLabel(e.target.value)}
                    className="mt-1 w-full rounded-lg border border-slate-300 px-3 py-2 text-sm"
                  />
                </div>
              ) : null}
              <div>
                <label className="block text-xs font-medium text-slate-600">4 to 6 digit PIN</label>
                <input
                  type="text"
                  inputMode="numeric"
                  pattern="\d{4,6}"
                  required
                  value={permPin}
                  onChange={(e) => setPermPin(e.target.value.replace(/\D/g, "").slice(0, 6))}
                  className="pin-digits mt-1 w-full rounded-lg border border-slate-300 px-3 py-2 text-lg font-semibold"
                />
              </div>
              {permError ? <p className="text-sm text-red-600">{permError}</p> : null}
            </div>
            <div className="mt-5 flex justify-end gap-2">
              <button
                type="button"
                onClick={() => setPermMode(null)}
                className="rounded-xl px-4 py-2 text-sm text-slate-600 hover:bg-slate-100"
              >
                Cancel
              </button>
              <button
                type="submit"
                disabled={permSubmitting}
                className="rounded-xl bg-slate-900 px-4 py-2 text-sm font-semibold text-white hover:bg-slate-800 disabled:opacity-50"
              >
                {permSubmitting ? "Saving…" : "Save code"}
              </button>
            </div>
          </form>
        </div>
      ) : null}
    </div>
  );
}
