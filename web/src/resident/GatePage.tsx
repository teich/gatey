import { useCallback, useEffect, useState, type FormEvent } from "react";
import { Link } from "react-router-dom";
import { Camera, DoorOpen, PartyPopper, Phone, RefreshCw, X } from "lucide-react";
import { apiFetch } from "../api/client";
import type { PartyModeResponse } from "../api/generated/PartyModeResponse";
import { useAuth } from "../auth/AuthContext";
import {
  countdownText,
  dateFromTimeInput,
  endOfDay,
  formatDateTime,
  formatPhoneNumber,
  spacedPin,
  timeInputValue,
} from "../lib/datetime";
import { useResident } from "./ResidentLayout";

export function GatePage() {
  const { me } = useAuth();
  const tz = me?.timeZone || "America/Los_Angeles";
  const { gateState, gateOpening, gateError, openGate, party, partyCanEnd, partyError, refreshParty, codes, now } =
    useResident();

  const [camTick, setCamTick] = useState(() => Date.now());
  const [expandedCam, setExpandedCam] = useState<"person" | "road" | null>(null);
  const [partyOpen, setPartyOpen] = useState(false);
  const [startChoice, setStartChoice] = useState<"now" | "later">("now");
  const [startTime, setStartTime] = useState("");
  const [endTime, setEndTime] = useState("");
  const [partySubmitting, setPartySubmitting] = useState(false);
  const [partyFormError, setPartyFormError] = useState("");

  useEffect(() => {
    if (!me?.camerasConfigured) return;
    const timer = window.setInterval(() => {
      if (document.visibilityState === "visible") setCamTick(Date.now());
    }, 30_000);
    return () => window.clearInterval(timer);
  }, [me?.camerasConfigured]);

  const openPartyDialog = useCallback(() => {
    const soon = new Date(Date.now() + 30 * 60_000);
    const nextHalf = Math.ceil(Date.now() / (30 * 60_000)) * 30 * 60_000;
    const candidate = new Date(nextHalf + 3 * 3_600_000);
    const eod = endOfDay(tz);
    setStartChoice("now");
    setStartTime(timeInputValue(soon, tz));
    setEndTime(timeInputValue(candidate > eod ? eod : candidate, tz));
    setPartyFormError("");
    setPartyOpen(true);
  }, [tz]);

  async function saveParty(e: FormEvent) {
    e.preventDefault();
    const startsAt = startChoice === "now" ? new Date() : dateFromTimeInput(startTime, tz);
    const endsAt = dateFromTimeInput(endTime, tz);
    if (startChoice === "later" && startsAt <= new Date()) {
      setPartyFormError("Choose a start time later today.");
      return;
    }
    if (endsAt <= startsAt) {
      setPartyFormError("The closing time must be after the starting time.");
      return;
    }
    setPartySubmitting(true);
    setPartyFormError("");
    try {
      await apiFetch<PartyModeResponse>("/api/party-mode", {
        method: "POST",
        body: JSON.stringify({ startsAt: startsAt.toISOString(), endsAt: endsAt.toISOString() }),
      });
      await refreshParty();
      setPartyOpen(false);
    } catch (err) {
      setPartyFormError(err instanceof Error ? err.message : "Could not save party mode.");
    } finally {
      setPartySubmitting(false);
    }
  }

  async function endParty() {
    setPartySubmitting(true);
    try {
      await apiFetch<PartyModeResponse>("/api/party-mode", { method: "DELETE" });
      await refreshParty();
    } finally {
      setPartySubmitting(false);
    }
  }

  const homeCode = codes.find((c) => c.kind === "home" && !c.disabledAt);
  const activeGuests = codes.filter((c) => {
    if (c.kind !== "temporary" || c.disabledAt) return false;
    const s = new Date(c.startsAt).getTime();
    const e = c.endsAt ? new Date(c.endsAt).getTime() : Infinity;
    return s <= now && e >= now;
  });

  const statusMeta: Record<typeof gateState, { label: string; dot: string; buttonLabel: string }> = {
    closed: { label: "Gate is closed", dot: "bg-emerald-500", buttonLabel: "Open Gate" },
    opening: { label: "Gate is opening…", dot: "bg-amber-500 animate-pulse", buttonLabel: "Opening…" },
    open: { label: "Gate is open", dot: "bg-sky-500", buttonLabel: "Gate is Open" },
    unknown: { label: "Checking gate status…", dot: "bg-slate-400", buttonLabel: "Open Gate" },
  };
  const sm = statusMeta[gateState];

  return (
    <div className="space-y-4">
      {/* Cameras */}
      {me?.camerasConfigured ? (
        <section className="rounded-2xl border border-slate-200 bg-white p-3 shadow-xs">
          <div className="mb-2 flex items-center justify-between">
            <span className="flex items-center gap-1.5 text-xs font-semibold tracking-wide text-slate-500 uppercase">
              <Camera className="size-3.5" /> Gate Cameras
            </span>
            <button
              type="button"
              onClick={() => setCamTick(Date.now())}
              className="inline-flex items-center gap-1 rounded-lg px-2 py-1 text-xs font-medium text-slate-600 hover:bg-slate-100"
            >
              <RefreshCw className="size-3.5" /> Refresh
            </button>
          </div>
          <div className="grid grid-cols-2 gap-2">
            {(["person", "road"] as const).map((cam) => (
              <button
                key={cam}
                type="button"
                onClick={() => setExpandedCam(cam)}
                className="group relative aspect-video overflow-hidden rounded-xl bg-slate-900"
              >
                <img
                  src={`/api/cameras/${cam}/snapshot?t=${camTick}`}
                  alt={`${cam} camera`}
                  className="size-full object-cover transition group-hover:scale-[1.02]"
                />
                <span className="absolute bottom-1.5 left-1.5 rounded bg-black/65 px-1.5 py-0.5 text-[11px] font-medium text-white capitalize">
                  {cam}
                </span>
              </button>
            ))}
          </div>
        </section>
      ) : null}

      {/* Primary Gate Control */}
      <section className="rounded-2xl border border-slate-200 bg-white p-5 shadow-xs">
        <div className="flex items-center gap-2 text-sm font-medium text-slate-700">
          <span className={`size-2.5 rounded-full ${sm.dot}`} />
          <span>{sm.label}</span>
        </div>
        {gateError ? (
          <p role="alert" className="mt-2 rounded-lg bg-red-50 px-3 py-2 text-xs text-red-700">
            {gateError}
          </p>
        ) : null}
        <button
          type="button"
          disabled={gateOpening || gateState !== "closed"}
          onClick={() => void openGate()}
          className="mt-4 flex w-full items-center justify-center gap-2 rounded-2xl bg-slate-900 px-5 py-4 text-base font-semibold text-white shadow-sm transition active:scale-[0.99] hover:bg-slate-800 disabled:bg-slate-300 disabled:text-slate-500"
        >
          <DoorOpen className="size-5" />
          {gateOpening ? "Opening…" : sm.buttonLabel}
        </button>

        {me?.gatePhoneNumber ? (
          <a
            href={`tel:${me.gatePhoneNumber}`}
            className="mt-3 flex items-center justify-center gap-2 rounded-xl border border-slate-200 px-4 py-2.5 text-sm font-medium text-slate-700 hover:bg-slate-50"
          >
            <Phone className="size-4" />
            Call to open: {formatPhoneNumber(me.gatePhoneNumber)}
          </a>
        ) : null}
      </section>

      {/* Party Mode */}
      <section className="rounded-2xl border border-slate-200 bg-white p-4 shadow-xs">
        <div className="flex items-start justify-between gap-3">
          <div>
            <h2 className="flex items-center gap-1.5 text-sm font-semibold text-slate-900">
              <PartyPopper className="size-4 text-amber-600" />
              Party Mode
            </h2>
            {party ? (
              <p className="mt-1 text-sm text-slate-600">
                {party.state === "active"
                  ? `Held open by ${party.householdName} · ${countdownText(party.endsAt, now)}`
                  : `Scheduled by ${party.householdName} for ${formatDateTime(party.startsAt, { hour: "numeric", minute: "2-digit" }, tz)}–${formatDateTime(party.endsAt, { hour: "numeric", minute: "2-digit" }, tz)}`}
              </p>
            ) : (
              <p className="mt-1 text-sm text-slate-500">Hold the gate open for guests today.</p>
            )}
          </div>
          {party ? (
            partyCanEnd ? (
              <button
                type="button"
                disabled={partySubmitting}
                onClick={() => void endParty()}
                className="shrink-0 rounded-xl bg-red-600 px-3.5 py-2 text-xs font-semibold text-white hover:bg-red-700 disabled:opacity-50"
              >
                {party.state === "scheduled" ? "Cancel" : "Close gate"}
              </button>
            ) : null
          ) : (
            <button
              type="button"
              onClick={openPartyDialog}
              className="shrink-0 rounded-xl border border-slate-300 px-3.5 py-2 text-xs font-semibold text-slate-800 hover:bg-slate-50"
            >
              Hold open
            </button>
          )}
        </div>
        {partyError ? <p className="mt-2 text-xs text-red-600">{partyError}</p> : null}
      </section>

      {/* Quick Codes Snapshot */}
      <section className="rounded-2xl border border-slate-200 bg-white p-4 shadow-xs">
        <div className="flex items-center justify-between">
          <div>
            <p className="text-xs font-semibold tracking-wide text-slate-500 uppercase">Household Code</p>
            <p className="pin-digits mt-1 text-2xl font-bold text-slate-900">
              {homeCode ? spacedPin(homeCode.pin) : "Not set"}
            </p>
            <p className="mt-1 text-xs text-slate-500">
              {activeGuests.length} active guest {activeGuests.length === 1 ? "code" : "codes"}
            </p>
          </div>
          <Link
            to="/codes"
            className="rounded-xl bg-slate-100 px-3.5 py-2 text-xs font-semibold text-slate-800 hover:bg-slate-200"
          >
            Manage codes
          </Link>
        </div>
      </section>

      {/* Expanded Camera Modal */}
      {expandedCam ? (
        <div
          className="fixed inset-0 z-50 flex items-center justify-center bg-black/80 p-4"
          onClick={() => setExpandedCam(null)}
        >
          <div className="relative w-full max-w-2xl" onClick={(e) => e.stopPropagation()}>
            <button
              type="button"
              aria-label="Close camera"
              onClick={() => setExpandedCam(null)}
              className="absolute -top-10 right-0 rounded-full bg-white/15 p-2 text-white hover:bg-white/25"
            >
              <X className="size-5" />
            </button>
            <img
              src={`/api/cameras/${expandedCam}/snapshot?t=${camTick}`}
              alt={`${expandedCam} camera`}
              className="w-full rounded-xl bg-black"
            />
          </div>
        </div>
      ) : null}

      {/* Party Mode Modal */}
      {partyOpen ? (
        <div className="fixed inset-0 z-50 flex items-end justify-center bg-black/50 p-4 sm:items-center">
          <form
            onSubmit={saveParty}
            className="w-full max-w-md rounded-2xl bg-white p-5 shadow-xl"
          >
            <div className="flex items-center justify-between">
              <h3 className="text-lg font-semibold text-slate-900">Hold gate open</h3>
              <button type="button" onClick={() => setPartyOpen(false)} className="text-slate-400 hover:text-slate-600">
                <X className="size-5" />
              </button>
            </div>
            <div className="mt-4 flex gap-2">
              {(["now", "later"] as const).map((choice) => (
                <button
                  key={choice}
                  type="button"
                  onClick={() => setStartChoice(choice)}
                  className={`flex-1 rounded-xl border px-3 py-2 text-sm font-medium ${
                    startChoice === choice
                      ? "border-slate-900 bg-slate-900 text-white"
                      : "border-slate-200 text-slate-700"
                  }`}
                >
                  {choice === "now" ? "Start now" : "Later today"}
                </button>
              ))}
            </div>
            {startChoice === "later" ? (
              <div className="mt-3">
                <label className="block text-xs font-medium text-slate-600">Start time</label>
                <input
                  type="time"
                  required
                  value={startTime}
                  onChange={(e) => setStartTime(e.target.value)}
                  className="mt-1 w-full rounded-lg border border-slate-300 px-3 py-2"
                />
              </div>
            ) : null}
            <div className="mt-3">
              <label className="block text-xs font-medium text-slate-600">Close gate at</label>
              <input
                type="time"
                required
                value={endTime}
                onChange={(e) => setEndTime(e.target.value)}
                className="mt-1 w-full rounded-lg border border-slate-300 px-3 py-2"
              />
            </div>
            {partyFormError ? <p className="mt-3 text-sm text-red-600">{partyFormError}</p> : null}
            <div className="mt-5 flex justify-end gap-2">
              <button
                type="button"
                onClick={() => setPartyOpen(false)}
                className="rounded-xl px-4 py-2 text-sm font-medium text-slate-600 hover:bg-slate-100"
              >
                Cancel
              </button>
              <button
                type="submit"
                disabled={partySubmitting}
                className="rounded-xl bg-slate-900 px-4 py-2 text-sm font-semibold text-white hover:bg-slate-800 disabled:opacity-50"
              >
                {partySubmitting ? "Saving…" : "Enable party mode"}
              </button>
            </div>
          </form>
        </div>
      ) : null}
    </div>
  );
}
