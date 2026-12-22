import { createContext, useCallback, useContext, useEffect, useRef, useState } from "react";
import { NavLink, Outlet } from "react-router-dom";
import { DoorOpen, KeyRound, MoreHorizontal } from "lucide-react";
import { apiFetch, useGateyEvents } from "../api/client";
import type { GateCodeWithUsage } from "../api/generated/GateCodeWithUsage";
import type { GateCodesResponse } from "../api/generated/GateCodesResponse";
import type { GateState } from "../api/generated/GateState";
import type { GateStatus } from "../api/generated/GateStatus";
import type { GateyEvent } from "../api/generated/GateyEvent";
import type { PartyModeResponse } from "../api/generated/PartyModeResponse";
import type { PartyModeView } from "../api/generated/PartyModeView";
import { useAuth } from "../auth/AuthContext";

type ResidentContextValue = {
  gateState: GateState;
  gateOpening: boolean;
  gateError: string;
  openGate: () => Promise<void>;
  refreshGate: () => Promise<void>;
  party: PartyModeView | null;
  partyCanEnd: boolean;
  partyError: string;
  refreshParty: () => Promise<void>;
  codes: GateCodeWithUsage[];
  codesReady: boolean;
  codesError: string;
  refreshCodes: () => Promise<void>;
  now: number;
};

const ResidentContext = createContext<ResidentContextValue | null>(null);

export function useResident() {
  const ctx = useContext(ResidentContext);
  if (!ctx) throw new Error("useResident must be used inside ResidentLayout");
  return ctx;
}

export function ResidentLayout() {
  const { me } = useAuth();
  const [gateState, setGateState] = useState<GateState>("unknown");
  const [gateOpening, setGateOpening] = useState(false);
  const [gateError, setGateError] = useState("");
  const [party, setParty] = useState<PartyModeView | null>(null);
  const [partyCanEnd, setPartyCanEnd] = useState(false);
  const [partyError, setPartyError] = useState("");
  const [codes, setCodes] = useState<GateCodeWithUsage[]>([]);
  const [codesReady, setCodesReady] = useState(false);
  const [codesError, setCodesError] = useState("");
  const [now, setNow] = useState(() => Date.now());
  const lastResumeRef = useRef(0);

  const householdId = me?.user.householdId;
  const isAdmin = Boolean(me?.user.isAdmin);

  const refreshGate = useCallback(async () => {
    try {
      const status = await apiFetch<GateStatus>("/api/gate");
      setGateState(status.state);
      setGateError("");
    } catch (err) {
      setGateError(err instanceof Error ? err.message : "Gate status is unavailable.");
    }
  }, []);

  const refreshParty = useCallback(async () => {
    try {
      const data = await apiFetch<PartyModeResponse>("/api/party-mode");
      setParty(data.party);
      setPartyCanEnd(data.canEnd);
      setPartyError("");
    } catch (err) {
      setPartyError(err instanceof Error ? err.message : "Party mode is unavailable.");
    }
  }, []);

  const refreshCodes = useCallback(async () => {
    try {
      const data = await apiFetch<GateCodesResponse>("/api/gate-codes");
      setCodes(data.codes);
      setCodesError("");
    } catch (err) {
      setCodesError(err instanceof Error ? err.message : "Could not load your gate codes.");
    } finally {
      setCodesReady(true);
    }
  }, []);

  useEffect(() => {
    void refreshGate();
    void refreshParty();
    void refreshCodes();
    const clock = window.setInterval(() => setNow(Date.now()), 30_000);
    return () => window.clearInterval(clock);
  }, [refreshCodes, refreshGate, refreshParty]);

  // Real-time SSE stream replaces v1's 5s / 15s polling timers!
  useGateyEvents(Boolean(householdId), (ev: GateyEvent) => {
    if (ev.type === "gate_status") {
      setGateState(ev.status.state);
      setGateError("");
    } else if (ev.type === "party_mode") {
      setParty(ev.party);
      setPartyCanEnd(Boolean(ev.party && (isAdmin || ev.party.householdId === householdId)));
      setPartyError("");
    } else if (ev.type === "codes_changed" && ev.household_id === householdId) {
      void refreshCodes();
    }
  });

  // Coalesced refresh on iOS PWA resume from background
  useEffect(() => {
    const onResume = () => {
      if (document.visibilityState !== "visible" || !navigator.onLine) return;
      const t = Date.now();
      if (t - lastResumeRef.current < 1_500) return;
      lastResumeRef.current = t;
      setNow(t);
      void refreshGate();
      void refreshParty();
      void refreshCodes();
    };
    window.addEventListener("pageshow", onResume);
    document.addEventListener("visibilitychange", onResume);
    return () => {
      window.removeEventListener("pageshow", onResume);
      document.removeEventListener("visibilitychange", onResume);
    };
  }, [refreshCodes, refreshGate, refreshParty]);

  const openGate = useCallback(async () => {
    if (gateOpening || gateState !== "closed") return;
    setGateOpening(true);
    setGateError("");
    try {
      const status = await apiFetch<GateStatus>("/api/gate", { method: "POST" });
      setGateState(status.state);
    } catch (err) {
      setGateError(err instanceof Error ? err.message : "Gate could not be opened. Try again.");
    } finally {
      setGateOpening(false);
    }
  }, [gateOpening, gateState]);

  const tabClass = ({ isActive }: { isActive: boolean }) =>
    `flex flex-1 flex-col items-center gap-1 py-2.5 text-xs font-medium transition ${
      isActive ? "text-slate-900" : "text-slate-500 hover:text-slate-700"
    }`;

  return (
    <ResidentContext.Provider
      value={{
        gateState,
        gateOpening,
        gateError,
        openGate,
        refreshGate,
        party,
        partyCanEnd,
        partyError,
        refreshParty,
        codes,
        codesReady,
        codesError,
        refreshCodes,
        now,
      }}
    >
      <div className="mx-auto flex min-h-dvh max-w-lg flex-col bg-slate-50 pb-20">
        <header className="sticky top-0 z-20 flex items-center gap-3 border-b border-slate-200 bg-white/95 px-4 py-3 backdrop-blur">
          <img src="/gatey-icon-192.png" alt="" className="size-10 rounded-xl" />
          <div className="min-w-0">
            <p className="text-xs font-semibold tracking-wide text-slate-500 uppercase">
              {me?.siteName || "Gatey"}
            </p>
            <h1 className="truncate text-lg font-semibold text-slate-900">{me?.user.householdName}</h1>
          </div>
        </header>

        <main className="flex-1 p-4">
          <Outlet />
        </main>

        <nav
          aria-label="Primary navigation"
          className="fixed inset-x-0 bottom-0 z-30 border-t border-slate-200 bg-white/95 pb-[env(safe-area-inset-bottom)] backdrop-blur"
        >
          <div className="mx-auto flex max-w-lg">
            <NavLink to="/" end className={tabClass}>
              <DoorOpen className="size-5" />
              Gate
            </NavLink>
            <NavLink to="/codes" className={tabClass}>
              <KeyRound className="size-5" />
              Codes
            </NavLink>
            <NavLink to="/more" className={tabClass}>
              <MoreHorizontal className="size-5" />
              More
            </NavLink>
          </div>
        </nav>
      </div>
    </ResidentContext.Provider>
  );
}
