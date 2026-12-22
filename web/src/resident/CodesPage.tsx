import { useCallback, useMemo, useState, type FormEvent, type ReactNode } from "react";
import { ChevronDown } from "lucide-react";
import { apiFetch } from "../api/client";
import type { GateCodeWithUsage } from "../api/generated/GateCodeWithUsage";
import type { HouseholdPermanentCode } from "../api/generated/HouseholdPermanentCode";
import { useAuth } from "../auth/AuthContext";
import { BackLink, BottomBar, Field, Note, PillButton, PillLink, Sheet, TextAction } from "../ui/kit";
import { classifyTemp, codeDetail, untilText } from "./format";
import { useResident } from "./ResidentLayout";

/** Text a resident sends to a guest. */
export function shareText(siteName: string, label: string, pin: string, endsAt: string | null, tz: string, nowMs: number) {
  const until = endsAt ? ` Works until ${untilText(endsAt, tz, nowMs)}.` : "";
  return `${siteName} code for ${label}: ${pin}.${until}`;
}

export async function shareOrCopy(title: string, text: string) {
  if (navigator.share) {
    try {
      await navigator.share({ title, text });
      return "shared" as const;
    } catch {
      // Share sheet dismissed: fall through to copying.
    }
  }
  await navigator.clipboard.writeText(text);
  return "copied" as const;
}

function SectionHead({ title, note }: { title: string; note: string }) {
  return (
    <div className="flex items-baseline justify-between border-b border-line pb-2">
      <h2 className="text-[17px] leading-6 font-semibold">{title}</h2>
      <span className="text-[14px] text-muted">{note}</span>
    </div>
  );
}

function CodeRow({
  label,
  detail,
  pin,
  struck = false,
  onClick,
}: {
  label: string;
  detail: string;
  pin: string;
  struck?: boolean;
  onClick?: () => void;
}) {
  const body: ReactNode = (
    <>
      <span className="flex min-w-0 flex-col gap-px">
        <span className="truncate text-[17px] leading-[22px] font-medium">{label}</span>
        <span className="truncate text-[14px] leading-[18px] text-muted">{detail}</span>
      </span>
      <span className={`pin pl-3 text-[19px] ${struck ? "text-muted line-through" : ""}`}>{pin}</span>
    </>
  );
  const cls = "flex h-[58px] w-full items-center justify-between border-b border-line text-left";
  return onClick ? (
    <button type="button" onClick={onClick} className={cls}>
      {body}
    </button>
  ) : (
    <div className={cls}>{body}</div>
  );
}

type Selected =
  | { type: "managed"; code: GateCodeWithUsage }
  | { type: "personal"; code: HouseholdPermanentCode };

export function CodesPage() {
  const { me } = useAuth();
  const tz = me?.timeZone || "America/Los_Angeles";
  const siteName = me?.siteName || "Gatey";
  const householdName = me?.user.householdName || "Household";
  const { codes, codesReady, codesError, refreshCodes, now } = useResident();

  const [copiedId, setCopiedId] = useState<string | null>(null);
  const [pastOpen, setPastOpen] = useState(false);
  const [selected, setSelected] = useState<Selected | null>(null);
  const [confirmDisable, setConfirmDisable] = useState(false);
  const [busy, setBusy] = useState(false);
  const [actionError, setActionError] = useState("");

  // House code / always-on code form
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

  const guests = useMemo(() => {
    const current: GateCodeWithUsage[] = [];
    const past: GateCodeWithUsage[] = [];
    for (const code of codes.filter((c) => c.kind === "temporary")) {
      const st = classifyTemp(code, now);
      if (st === "active" || st === "upcoming") current.push(code);
      else past.push(code);
    }
    return { current, past };
  }, [codes, now]);

  const flashCopied = useCallback((id: string) => {
    setCopiedId(id);
    window.setTimeout(() => setCopiedId((cur) => (cur === id ? null : cur)), 2000);
  }, []);

  async function copyPin(id: string, pin: string) {
    try {
      await navigator.clipboard.writeText(pin);
      flashCopied(id);
    } catch {
      // Clipboard can be refused; the digits are on screen either way.
    }
  }

  async function share(code: GateCodeWithUsage) {
    try {
      const result = await shareOrCopy(`${siteName} code`, shareText(siteName, code.label, code.pin, code.endsAt, tz, now));
      if (result === "copied") flashCopied(`share:${code.id}`);
    } catch {
      setActionError("Could not share. Copy the digits instead.");
    }
  }

  const closeSelected = useCallback(() => {
    setSelected(null);
    setConfirmDisable(false);
    setActionError("");
  }, []);

  async function disableSelected() {
    if (selected?.type !== "managed") return;
    setBusy(true);
    setActionError("");
    try {
      await apiFetch(`/api/gate-codes/${encodeURIComponent(selected.code.id)}`, { method: "DELETE" });
      await refreshCodes();
      closeSelected();
    } catch (err) {
      setActionError(err instanceof Error ? err.message : "Could not turn off this code.");
    } finally {
      setBusy(false);
    }
  }

  function openHomeForm() {
    setPermMode("home");
    setPermTargetId(homeCode?.id || "");
    setPermLabel(`${householdName} gate code`);
    setPermPin(homeCode?.pin || "");
    setPermError("");
  }

  function openOngoingForm() {
    setPermMode("ongoing");
    setPermTargetId("");
    setPermLabel("");
    setPermPin("");
    setPermError("");
  }
  const closePermForm = useCallback(() => setPermMode(null), []);

  async function submitPermanent(e: FormEvent) {
    e.preventDefault();
    if (!/^\d{4,6}$/.test(permPin.trim())) {
      setPermError("Use 4 to 6 digits.");
      return;
    }
    if (permMode === "ongoing" && !permLabel.trim()) {
      setPermError("Name is required.");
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
      setPermError(err instanceof Error ? err.message : "Could not save this code.");
    } finally {
      setPermSubmitting(false);
    }
  }

  const sel = selected?.code;
  const selManaged = selected?.type === "managed" ? selected.code : null;

  return (
    <>
      <BackLink to="/">Gate</BackLink>

      <div className="flex flex-col gap-0.5 px-6 pt-2.5">
        <div className="flex items-center justify-between">
          <h2 className="text-[17px] leading-6 font-semibold">House code</h2>
          <div className="flex gap-5">
            {homeCode ? (
              <TextAction onClick={() => void copyPin(homeCode.id, homeCode.pin)}>
                {copiedId === homeCode.id ? "Copied" : "Copy"}
              </TextAction>
            ) : null}
            <TextAction onClick={openHomeForm}>{homeCode ? "Change" : "Set"}</TextAction>
          </div>
        </div>
        <h1 className={`pin text-[60px] leading-[66px] tracking-[0.06em] ${homeCode ? "" : "text-muted"}`}>
          {homeCode ? homeCode.pin : "----"}
        </h1>
        <Note>{homeCode ? "Shared by everyone at your house" : "Not set yet"}</Note>
      </div>

      {codesError ? (
        <div className="px-6 pt-4">
          <Note tone="danger">{codesError}</Note>
        </div>
      ) : null}

      <section className="mx-6 mt-[22px] flex flex-col">
        <SectionHead title="Always on" note="No end date" />
        {ongoingCodes.map((code) => (
          <CodeRow
            key={code.id}
            label={code.label}
            detail={codeDetail(code, tz, now)}
            pin={code.pin}
            onClick={() => setSelected({ type: "managed", code })}
          />
        ))}
        {personalCodes.map((code) => (
          <CodeRow
            key={code.id}
            label={code.label}
            detail="Personal PIN"
            pin={code.pin}
            onClick={() => setSelected({ type: "personal", code })}
          />
        ))}
        <TextAction onClick={openOngoingForm} className="self-start">
          Add always-on code
        </TextAction>
      </section>

      <section className="mx-6 mt-4 flex flex-col">
        <SectionHead title="Guests" note="Expire by themselves" />
        {!codesReady ? (
          <p className="flex h-[58px] items-center border-b border-line text-[15px] text-muted">Loading…</p>
        ) : guests.current.length === 0 ? (
          <p className="flex h-[58px] items-center border-b border-line text-[15px] text-muted">None active</p>
        ) : (
          guests.current.map((code) => (
            <CodeRow
              key={code.id}
              label={code.label}
              detail={codeDetail(code, tz, now)}
              pin={code.pin}
              onClick={() => setSelected({ type: "managed", code })}
            />
          ))
        )}
        {guests.past.length > 0 ? (
          <>
            <button
              type="button"
              aria-expanded={pastOpen}
              onClick={() => setPastOpen((v) => !v)}
              className="flex h-11 items-center gap-1 self-start text-[15px] text-muted"
            >
              Past and cancelled ({guests.past.length})
              <ChevronDown aria-hidden="true" className={`size-[18px] transition ${pastOpen ? "rotate-180" : ""}`} />
            </button>
            {pastOpen
              ? guests.past.map((code) => (
                  <CodeRow key={code.id} label={code.label} detail={codeDetail(code, tz, now)} pin={code.pin} struck />
                ))
              : null}
          </>
        ) : null}
      </section>

      <div className="min-h-6 grow" />

      <BottomBar>
        <PillLink to="/codes/new" size="md">
          New guest code
        </PillLink>
      </BottomBar>

      {sel ? (
        <Sheet title={sel.label} onClose={closeSelected}>
          <div className="flex flex-col gap-1">
            <p className="pin text-[44px] leading-[52px] tracking-[0.06em]">{sel.pin}</p>
            <Note>{selManaged ? codeDetail(selManaged, tz, now) : "Personal PIN. An administrator manages it."}</Note>
          </div>
          {actionError ? <Note tone="danger">{actionError}</Note> : null}
          {confirmDisable && selManaged ? (
            <div className="flex flex-col gap-3">
              <p className="text-[17px] font-medium">Turn off {sel.pin}? It stops working right away.</p>
              <PillButton size="md" disabled={busy} onClick={() => void disableSelected()}>
                {busy ? "Turning off…" : "Turn off"}
              </PillButton>
              <PillButton size="md" look="outline" disabled={busy} onClick={() => setConfirmDisable(false)}>
                Keep
              </PillButton>
            </div>
          ) : (
            <div className="flex flex-col gap-3">
              {selManaged ? (
                <PillButton size="md" onClick={() => void share(selManaged)}>
                  {copiedId === `share:${sel.id}` ? "Copied message" : "Share"}
                </PillButton>
              ) : null}
              <PillButton size="md" look="outline" onClick={() => void copyPin(sel.id, sel.pin)}>
                {copiedId === sel.id ? "Copied" : "Copy digits"}
              </PillButton>
              {selManaged ? (
                <TextAction onClick={() => setConfirmDisable(true)} className="self-center !text-danger">
                  Turn off this code
                </TextAction>
              ) : null}
            </div>
          )}
        </Sheet>
      ) : null}

      {permMode ? (
        <Sheet title={permMode === "home" ? "House code" : "Always-on code"} onClose={closePermForm}>
          <form onSubmit={submitPermanent} className="flex flex-col gap-5">
            {permMode === "ongoing" ? (
              <Field
                label="Name"
                type="text"
                required
                placeholder="Gardener, cleaner"
                value={permLabel}
                onChange={(e) => setPermLabel(e.target.value)}
              />
            ) : (
              <Note>Everyone at your house uses this at the keypad.</Note>
            )}
            <Field
              label="Digits"
              hint="4 to 6"
              type="text"
              inputMode="numeric"
              autoComplete="off"
              pattern="\d{4,6}"
              required
              value={permPin}
              onChange={(e) => setPermPin(e.target.value.replace(/\D/g, "").slice(0, 6))}
              className="pin !text-[20px]"
            />
            {permError ? <Note tone="danger">{permError}</Note> : null}
            <PillButton type="submit" size="md" disabled={permSubmitting}>
              {permSubmitting ? "Saving…" : "Save code"}
            </PillButton>
          </form>
        </Sheet>
      ) : null}
    </>
  );
}
