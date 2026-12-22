import { createContext, useCallback, useContext, useEffect, useRef, useState } from "react";
import { Outlet, useLocation } from "react-router-dom";
import { apiFetch, useGateyEvents } from "../api/client";
import type { GateCodeWithUsage } from "../api/generated/GateCodeWithUsage";
import type { GateCodesResponse } from "../api/generated/GateCodesResponse";
import type { GateState } from "../api/generated/GateState";
import type { GateStatus } from "../api/generated/GateStatus";
import type { GateyEvent } from "../api/generated/GateyEvent";
import type { PartyModeResponse } from "../api/generated/PartyModeResponse";
import type { PartyModeView } from "../api/generated/PartyModeView";
import { useAuth } from "../auth/AuthContext";
import { Screen, useShellChrome } from "../ui/kit";

type ResidentContextValue = {
  gateState: GateState;
  gateOpening: boolean;
  gateError: string;
  /** When this client last heard the gate's state from the server. */
  gateCheckedAt: number | null;
  /** When this client last opened the gate, if it did. */
  openedByMeAt: number | null;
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
  const [gateCheckedAt, setGateCheckedAt] = useState<number | null>(null);
  const [openedByMeAt, setOpenedByMeAt] = useState<number | null>(null);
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
      setGateCheckedAt(Date.now());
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
      setGateCheckedAt(Date.now());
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
      setGateCheckedAt(Date.now());
      setOpenedByMeAt(Date.now());
    } catch (err) {
      setGateError(err instanceof Error ? err.message : "Gate could not be opened. Try again.");
    } finally {
      setGateOpening(false);
    }
  }, [gateOpening, gateState]);

  // The whole screen changes colour while the gate is not closed, on the gate screen only.
  const onGateScreen = useLocation().pathname === "/";
  useShellChrome(onGateScreen && (gateState === "open" || gateState === "opening"));

  return (
    <ResidentContext.Provider
      value={{
        gateState,
        gateOpening,
        gateError,
        gateCheckedAt,
        openedByMeAt,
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
      <Screen>
        <Outlet />
      </Screen>
    </ResidentContext.Provider>
  );
}
