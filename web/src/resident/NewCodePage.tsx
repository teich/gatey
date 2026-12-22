import { useState, type FormEvent } from "react";
import { apiFetch } from "../api/client";
import type { GateCode } from "../api/generated/GateCode";
import { useAuth } from "../auth/AuthContext";
import { dateFromLocalInput, dateTimeInputValue, endOfDay, formatDateTime } from "../lib/datetime";
import { BackLink, BottomBar, Choice, Field, Note, PillButton, PillLink } from "../ui/kit";
import { shareOrCopy, shareText } from "./CodesPage";
import { untilText } from "./format";
import { useResident } from "./ResidentLayout";

type Duration = "today" | "week" | "custom";

export function NewCodePage() {
  const { me } = useAuth();
  const tz = me?.timeZone || "America/Los_Angeles";
  const siteName = me?.siteName || "Gatey";
  const { refreshCodes, now } = useResident();

  const [label, setLabel] = useState("");
  const [duration, setDuration] = useState<Duration>("today");
  const [customStart, setCustomStart] = useState(() => dateTimeInputValue(new Date(), tz));
  const [customEnd, setCustomEnd] = useState(() => dateTimeInputValue(endOfDay(tz), tz));
  const [submitting, setSubmitting] = useState(false);
  const [error, setError] = useState("");
  const [created, setCreated] = useState<GateCode | null>(null);
  const [copied, setCopied] = useState<"" | "digits" | "message">("");

  const weekEnd = endOfDay(tz, new Date(now), 6);

  async function submit(e: FormEvent) {
    e.preventDefault();
    const cur = new Date();
    let startsAt = cur;
    let endsAt = endOfDay(tz, cur);
    if (duration === "week") endsAt = endOfDay(tz, cur, 6);
    if (duration === "custom") {
      startsAt = dateFromLocalInput(customStart, tz);
      endsAt = dateFromLocalInput(customEnd, tz);
      if (Number.isNaN(startsAt.valueOf()) || Number.isNaN(endsAt.valueOf())) {
        setError("Start and end are both required.");
        return;
      }
      if (endsAt <= startsAt) {
        setError("End must be after start.");
        return;
      }
    }
    setSubmitting(true);
    setError("");
    try {
      const res = await apiFetch<{ code: GateCode }>("/api/gate-codes", {
        method: "POST",
        body: JSON.stringify({
          label: label.trim() || "Guest",
          kind: "temporary",
          startsAt: startsAt.toISOString(),
          endsAt: endsAt.toISOString(),
        }),
      });
      setCreated(res.code);
      void refreshCodes();
    } catch (err) {
      setError(err instanceof Error ? err.message : "Could not create the code.");
    } finally {
      setSubmitting(false);
    }
  }

  function flash(kind: "digits" | "message") {
    setCopied(kind);
    window.setTimeout(() => setCopied(""), 2000);
  }

  async function share(code: GateCode) {
    try {
      const result = await shareOrCopy(`${siteName} code`, shareText(siteName, code.label, code.pin, code.endsAt, tz, now));
      if (result === "copied") flash("message");
    } catch {
      setError("Could not share. Copy the digits instead.");
    }
  }

  async function copyDigits(code: GateCode) {
    try {
      await navigator.clipboard.writeText(code.pin);
      flash("digits");
    } catch {
      // Clipboard can be refused; the digits are on screen either way.
    }
  }

  if (created) {
    const starts = new Date(created.startsAt).getTime() > Date.now() + 60_000;
    return (
      <>
        <BackLink to="/codes">Codes</BackLink>
        <div className="flex flex-col gap-2 px-6 pt-3.5">
          <h1 className="font-display text-[30px] leading-[38px] tracking-[-0.02em]">
            Code
            <br />
            ready
          </h1>
          <p className="pin pt-4 text-[60px] leading-[66px] tracking-[0.06em]">{created.pin}</p>
          <p className="text-[17px] font-medium">{created.label}</p>
          <Note>
            {starts
              ? `Starts ${formatDateTime(created.startsAt, { month: "short", day: "numeric", hour: "numeric", minute: "2-digit" }, tz)}. `
              : ""}
            {created.endsAt ? `Works until ${untilText(created.endsAt, tz, now)}.` : ""}
          </Note>
          {error ? <Note tone="danger">{error}</Note> : null}
        </div>
        <div aria-hidden="true" className="retro-grid mt-2.5 min-h-6 grow" />
        <BottomBar>
          <div className="flex flex-col gap-3">
            <PillButton onClick={() => void share(created)}>{copied === "message" ? "Copied message" : "Share"}</PillButton>
            <PillButton look="outline" size="md" onClick={() => void copyDigits(created)}>
              {copied === "digits" ? "Copied" : "Copy digits"}
            </PillButton>
            <PillLink to="/codes" look="outline" size="md">
              Done
            </PillLink>
          </div>
        </BottomBar>
      </>
    );
  }

  return (
    <form onSubmit={submit} className="flex grow flex-col">
      <BackLink to="/codes">Codes</BackLink>
      <h1 className="px-6 pt-3.5 font-display text-[30px] leading-[38px] tracking-[-0.02em]">
        New guest
        <br />
        code
      </h1>

      <div className="px-6 pt-7">
        <Field
          label="Name"
          hint="Optional"
          type="text"
          maxLength={80}
          autoComplete="off"
          placeholder="Susan, gardener, plumber"
          value={label}
          onChange={(e) => setLabel(e.target.value)}
        />
      </div>

      <div role="radiogroup" aria-labelledby="works-label" className="flex flex-col gap-2 px-6 pt-7">
        <span id="works-label" className="text-[17px] font-semibold">
          Works
        </span>
        <Choice name="works" label="Today" detail="Until midnight" checked={duration === "today"} onChange={() => setDuration("today")} />
        <Choice
          name="works"
          label="7 days"
          detail={`Until ${formatDateTime(weekEnd, { month: "short", day: "numeric" }, tz)}`}
          checked={duration === "week"}
          onChange={() => setDuration("week")}
        />
        <Choice
          name="works"
          label="Custom"
          detail="Pick start and end"
          checked={duration === "custom"}
          onChange={() => setDuration("custom")}
        />
      </div>

      {duration === "custom" ? (
        <div className="flex flex-col gap-5 px-6 pt-5">
          <Field label="Starts" type="datetime-local" required value={customStart} onChange={(e) => setCustomStart(e.target.value)} />
          <Field label="Ends" type="datetime-local" required value={customEnd} onChange={(e) => setCustomEnd(e.target.value)} />
        </div>
      ) : null}

      <div className="flex flex-col gap-2 px-6 pt-5">
        <Note>Gatey picks the digits. Share them from the next screen.</Note>
        {error ? <Note tone="danger">{error}</Note> : null}
      </div>

      <div className="min-h-6 grow" />

      <BottomBar>
        <PillButton type="submit" disabled={submitting}>
          {submitting ? "Creating…" : "Create code"}
        </PillButton>
      </BottomBar>
    </form>
  );
}
