import { useCallback, useEffect, useState, type FormEvent, type ReactNode } from "react";
import { Link } from "react-router-dom";
import { ChevronRight, RefreshCw, X } from "lucide-react";
import { apiFetch } from "../api/client";
import type { PartyModeResponse } from "../api/generated/PartyModeResponse";
import { useAuth } from "../auth/AuthContext";
import { dateFromTimeInput, endOfDay, timeInputValue } from "../lib/datetime";
import { BottomBar, Choice, Field, Note, PillButton, Sheet, Wordmark } from "../ui/kit";
import { classifyTemp, clock } from "./format";
import { useResident } from "./ResidentLayout";

type Camera = "person" | "road";
const CAMERAS: { id: Camera; label: string }[] = [
  { id: "person", label: "Call box" },
  { id: "road", label: "Road" },
];

const rowClass = "flex h-[58px] w-full items-center justify-between border-t border-line text-left text-[17px] font-medium";

function RowValue({ children }: { children: ReactNode }) {
  return (
    <span className="flex items-center gap-2 font-normal text-muted">
      {children}
      <ChevronRight aria-hidden="true" className="size-[18px] text-action" />
    </span>
  );
}

function CameraTile({
  camera,
  label,
  tick,
  active,
  onOpen,
}: {
  camera: Camera;
  label: string;
  tick: number;
  active: boolean;
  onOpen: () => void;
}) {
  const src = active ? `/api/cameras/${camera}/stream?t=${tick}` : `/api/cameras/${camera}/snapshot?t=${tick}`;
  const [failedSrc, setFailedSrc] = useState("");
  const failed = failedSrc === src;
  return (
    <button
      type="button"
      onClick={onOpen}
      aria-label={`Enlarge ${label} camera`}
      className="relative h-[124px] overflow-hidden rounded-lg bg-slot text-[12px] text-slot-ink"
    >
      {failed ? (
        <span className="flex size-full items-center justify-center">No image</span>
      ) : (
        <img src={src} alt="" onError={() => setFailedSrc(src)} className="size-full object-cover" />
      )}
      <span className="absolute bottom-2 left-2 rounded-[3px] bg-chip px-[7px] py-1 font-display text-[9px] leading-none tracking-[0.12em] text-chip-ink uppercase">
        {label}
      </span>
    </button>
  );
}

export function GatePage() {
  const { me } = useAuth();
  const tz = me?.timeZone || "America/Los_Angeles";
  const {
    gateState,
    gateOpening,
    gateError,
    gateCheckedAt,
    openedByMeAt,
    openGate,
    party,
    partyCanEnd,
    partyError,
    refreshParty,
    codes,
    now,
  } = useResident();

  const [camTick, setCamTick] = useState(() => Date.now());
  const [pageVisible, setPageVisible] = useState(() =>
    typeof document === "undefined" ? true : document.visibilityState === "visible",
  );
  const [expandedCam, setExpandedCam] = useState<Camera | null>(null);
  const [copied, setCopied] = useState(false);
  const [partyOpen, setPartyOpen] = useState(false);
  const [startChoice, setStartChoice] = useState<"now" | "later">("now");
  const [startTime, setStartTime] = useState("");
  const [endTime, setEndTime] = useState("");
  const [partySubmitting, setPartySubmitting] = useState(false);
  const [partyFormError, setPartyFormError] = useState("");

  // Pause live MJPEG streams when the browser/PWA goes into the background, and
  // reconnect seamlessly when returning to the foreground.
  useEffect(() => {
    if (!me?.camerasConfigured) return;
    const onVisibility = () => {
      const visible = document.visibilityState === "visible";
      setPageVisible(visible);
      if (visible) setCamTick(Date.now());
    };
    document.addEventListener("visibilitychange", onVisibility);
    return () => document.removeEventListener("visibilitychange", onVisibility);
  }, [me?.camerasConfigured]);

  const openPartySheet = useCallback(() => {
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
  const closePartySheet = useCallback(() => setPartyOpen(false), []);
  const closeCamera = useCallback(() => setExpandedCam(null), []);

  async function saveParty(e: FormEvent) {
    e.preventDefault();
    const startsAt = startChoice === "now" ? new Date() : dateFromTimeInput(startTime, tz);
    const endsAt = dateFromTimeInput(endTime, tz);
    if (startChoice === "later" && startsAt <= new Date()) {
      setPartyFormError("Start time must be later today.");
      return;
    }
    if (endsAt <= startsAt) {
      setPartyFormError("Closing time must be after the start.");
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
    setPartyFormError("");
    try {
      await apiFetch<PartyModeResponse>("/api/party-mode", { method: "DELETE" });
      await refreshParty();
      setPartyOpen(false);
    } catch (err) {
      setPartyFormError(err instanceof Error ? err.message : "Could not end party mode.");
    } finally {
      setPartySubmitting(false);
    }
  }

  async function copyHomeCode(pin: string) {
    try {
      await navigator.clipboard.writeText(pin);
      setCopied(true);
      window.setTimeout(() => setCopied(false), 2000);
    } catch {
      // Clipboard can be refused; the digits are on screen either way.
    }
  }

  const homeCode = codes.find((c) => c.kind === "home" && !c.disabledAt);
  const activeGuests = codes.filter((c) => c.kind === "temporary" && classifyTemp(c, now) === "active").length;

  const notClosed = gateState === "open" || gateState === "opening";
  const heldOpen = notClosed && party?.state === "active";
  const headline: [string, string] = heldOpen
    ? ["Gate", "held open"]
    : gateState === "open"
      ? ["Gate", "open"]
      : gateState === "opening"
        ? ["Gate", "opening"]
        : gateState === "closed"
          ? ["Gate", "closed"]
          : ["Checking", "gate"];

  const openedRecently = notClosed && openedByMeAt !== null && now - openedByMeAt < 5 * 60_000;
  const detail = heldOpen
    ? `Party mode · ${party.householdName} · until ${clock(party.endsAt, tz)}`
    : openedRecently
      ? `Opened by you ${clock(openedByMeAt, tz)}`
      : gateCheckedAt
        ? `Checked ${clock(gateCheckedAt, tz)}`
        : "";

  const partyValue = !party ? "Off" : party.state === "active" ? `Until ${clock(party.endsAt, tz)}` : `From ${clock(party.startsAt, tz)}`;

  return (
    <>
      <header className="flex h-11 items-center justify-between px-6">
        <Wordmark />
        <Link to="/settings" className="flex h-11 items-center pl-4 text-[15px] font-medium text-muted">
          Settings
        </Link>
      </header>

      <div className="flex flex-col gap-2 px-6 pt-3.5">
        <h1 aria-live="polite" className="font-display text-[42px] leading-[48px] tracking-[-0.02em]">
          {headline[0]}
          <br />
          {headline[1]}
        </h1>
        <p className="min-h-[22px] text-[15px] leading-[22px] text-muted">{detail}</p>
        {gateError ? <Note tone="danger">{gateError}</Note> : null}
      </div>

      {me?.camerasConfigured ? (
        <div className="grid grid-cols-2 gap-2.5 px-6 pt-[22px]">
          {CAMERAS.map((cam) => (
            <CameraTile
              key={cam.id}
              camera={cam.id}
              label={cam.label}
              tick={camTick}
              active={pageVisible && expandedCam === null}
              onOpen={() => setExpandedCam(cam.id)}
            />
          ))}
        </div>
      ) : null}

      <div className="mx-6 mt-5 flex flex-col border-b border-line">
        {homeCode ? (
          <button type="button" onClick={() => void copyHomeCode(homeCode.pin)} className={rowClass}>
            <span>House code</span>
            <span className="flex items-center gap-3.5">
              <span className="pin text-[20px]">{homeCode.pin}</span>
              <span className="action w-[52px] text-right text-[15px]" aria-live="polite">
                {copied ? "Copied" : "Copy"}
              </span>
            </span>
          </button>
        ) : (
          <Link to="/codes" className={rowClass}>
            <span>House code</span>
            <RowValue>Not set</RowValue>
          </Link>
        )}
        <Link to="/codes" className={rowClass}>
          <span>Guest codes</span>
          <RowValue>{activeGuests} active</RowValue>
        </Link>
        <button type="button" onClick={openPartySheet} className={rowClass}>
          <span>Party mode</span>
          <RowValue>{partyValue}</RowValue>
        </button>
      </div>
      {partyError ? (
        <div className="px-6 pt-2">
          <Note tone="danger">{partyError}</Note>
        </div>
      ) : null}

      <div aria-hidden="true" className="retro-grid mt-2.5 min-h-6 grow" />

      <BottomBar>
        {heldOpen && partyCanEnd ? (
          <PillButton disabled={partySubmitting} onClick={() => void endParty()}>
            {partySubmitting ? "Closing…" : "End party mode"}
          </PillButton>
        ) : notClosed ? (
          <PillButton look="outline" disabled>
            {gateState === "opening" ? "Gate opening" : "Gate is open"}
          </PillButton>
        ) : (
          <PillButton disabled={gateOpening || gateState !== "closed"} onClick={() => void openGate()}>
            {gateOpening ? "Opening…" : "Open gate"}
          </PillButton>
        )}
      </BottomBar>

      {expandedCam ? (
        <div className="fixed inset-0 z-50 flex flex-col bg-black text-white" onClick={closeCamera}>
          <div
            className="flex items-center justify-between px-4 pt-[max(env(safe-area-inset-top),12px)]"
            onClick={(e) => e.stopPropagation()}
          >
            <span className="font-display text-[13px] tracking-[0.14em] uppercase">
              {CAMERAS.find((c) => c.id === expandedCam)?.label}
            </span>
            <div className="flex">
              <button type="button" aria-label="Refresh camera" onClick={() => setCamTick(Date.now())} className="flex size-11 items-center justify-center">
                <RefreshCw aria-hidden="true" className="size-5" />
              </button>
              <button type="button" aria-label="Close camera" onClick={closeCamera} className="flex size-11 items-center justify-center">
                <X aria-hidden="true" className="size-[22px]" />
              </button>
            </div>
          </div>
          <div className="flex grow items-center justify-center p-2">
            <img
              src={`/api/cameras/${expandedCam}/stream?t=${camTick}`}
              alt={`${CAMERAS.find((c) => c.id === expandedCam)?.label} camera`}
              onClick={(e) => e.stopPropagation()}
              className="max-h-full max-w-full rounded-lg"
            />
          </div>
        </div>
      ) : null}

      {partyOpen ? (
        <Sheet title="Party mode" onClose={closePartySheet}>
          {party ? (
            <>
              <div className="flex flex-col gap-1">
                <p className="text-[17px] font-medium">
                  {party.state === "active"
                    ? `On until ${clock(party.endsAt, tz)}`
                    : `${clock(party.startsAt, tz)} to ${clock(party.endsAt, tz)} today`}
                </p>
                <Note>
                  Set by {party.householdName}. {party.state === "active" ? "The gate is held open." : "The gate will be held open."}
                </Note>
              </div>
              {partyFormError ? <Note tone="danger">{partyFormError}</Note> : null}
              {partyCanEnd ? (
                <PillButton size="md" disabled={partySubmitting} onClick={() => void endParty()}>
                  {partySubmitting ? "Working…" : party.state === "active" ? "End now" : "Cancel party mode"}
                </PillButton>
              ) : null}
            </>
          ) : (
            <form onSubmit={saveParty} className="flex flex-col gap-5">
              <Note>Holds the gate open for guests. Today only.</Note>
              <div role="radiogroup" aria-labelledby="party-starts-label" className="flex flex-col gap-2">
                <span id="party-starts-label" className="text-[17px] font-semibold">
                  Starts
                </span>
                <Choice name="party-start" label="Now" checked={startChoice === "now"} onChange={() => setStartChoice("now")} />
                <Choice
                  name="party-start"
                  label="Later today"
                  checked={startChoice === "later"}
                  onChange={() => setStartChoice("later")}
                />
              </div>
              {startChoice === "later" ? (
                <Field label="Start time" type="time" required value={startTime} onChange={(e) => setStartTime(e.target.value)} />
              ) : null}
              <Field label="Closes at" type="time" required value={endTime} onChange={(e) => setEndTime(e.target.value)} />
              {partyFormError ? <Note tone="danger">{partyFormError}</Note> : null}
              <PillButton type="submit" size="md" disabled={partySubmitting}>
                {partySubmitting ? "Saving…" : startChoice === "now" ? "Hold gate open" : "Schedule"}
              </PillButton>
            </form>
          )}
        </Sheet>
      ) : null}
    </>
  );
}
