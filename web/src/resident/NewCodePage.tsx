import { useState, type FormEvent } from "react";
import { apiFetch } from "../api/client";
import type { CodeSchedule } from "../api/generated/CodeSchedule";
import type { GateCode } from "../api/generated/GateCode";
import type { Weekday } from "../api/generated/Weekday";
import { useAuth } from "../auth/AuthContext";
import { dateFromLocalInput, dateTimeInputValue, endOfDay, formatDateTime } from "../lib/datetime";
import { BackLink, BottomBar, Choice, Field, Note, PillButton, PillLink, TextAction } from "../ui/kit";
import { shareOrCopy, shareText } from "./CodesPage";
import { codeRuleSummary } from "./format";
import { useResident } from "./ResidentLayout";

type ExpiryChoice = "today" | "week" | "never" | "custom";
type HoursChoice = "anytime" | "weekdays" | "custom";

const DAY_OPTIONS: { id: Weekday; letter: string; name: string }[] = [
  { id: "sun", letter: "S", name: "Sunday" },
  { id: "mon", letter: "M", name: "Monday" },
  { id: "tue", letter: "T", name: "Tuesday" },
  { id: "wed", letter: "W", name: "Wednesday" },
  { id: "thu", letter: "T", name: "Thursday" },
  { id: "fri", letter: "F", name: "Friday" },
  { id: "sat", letter: "S", name: "Saturday" },
];

const WEEKDAYS_DEFAULT: Weekday[] = ["mon", "tue", "wed", "thu", "fri"];

export function NewCodePage() {
  const { me } = useAuth();
  const tz = me?.timeZone || "America/Los_Angeles";
  const siteName = me?.siteName || "Gatey";
  const { refreshCodes, now } = useResident();

  const [label, setLabel] = useState("");
  const [expiry, setExpiry] = useState<ExpiryChoice>("today");
  const [customStart, setCustomStart] = useState(() => dateTimeInputValue(new Date(), tz));
  const [customEnd, setCustomEnd] = useState(() => dateTimeInputValue(endOfDay(tz), tz));

  const [hours, setHours] = useState<HoursChoice>("anytime");
  const [days, setDays] = useState<Weekday[]>(WEEKDAYS_DEFAULT);
  const [startTime, setStartTime] = useState("08:00");
  const [endTime, setEndTime] = useState("17:00");

  const [customPinEnabled, setCustomPinEnabled] = useState(false);
  const [customPin, setCustomPin] = useState("");

  const [submitting, setSubmitting] = useState(false);
  const [error, setError] = useState("");
  const [created, setCreated] = useState<GateCode | null>(null);
  const [copied, setCopied] = useState<"" | "digits" | "message">("");

  const weekEnd = endOfDay(tz, new Date(now), 6);

  function toggleDay(day: Weekday) {
    setDays((prev) => (prev.includes(day) ? prev.filter((d) => d !== day) : [...prev, day]));
  }

  async function submit(e: FormEvent) {
    e.preventDefault();
    const trimmedLabel = label.trim();
    if (expiry === "never" && !trimmedLabel) {
      setError("Enter a name for a code with no end date.");
      return;
    }

    const cur = new Date();
    let startsAt = cur;
    let endsAt: Date | null = null;

    if (expiry === "today") {
      endsAt = endOfDay(tz, cur);
    } else if (expiry === "week") {
      endsAt = endOfDay(tz, cur, 6);
    } else if (expiry === "custom") {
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

    let schedule: CodeSchedule | null = null;
    if (hours === "weekdays") {
      schedule = { days: WEEKDAYS_DEFAULT, startTime: "08:00", endTime: "17:00" };
    } else if (hours === "custom") {
      if (days.length === 0) {
        setError("Pick at least one day of the week.");
        return;
      }
      if (!startTime || !endTime || endTime <= startTime) {
        setError("End time must be after start time.");
        return;
      }
      schedule = { days, startTime, endTime };
    }

    const pin = customPinEnabled ? customPin.trim() : "";
    if (customPinEnabled && !/^\d{4,6}$/.test(pin)) {
      setError("Use 4 to 6 digits, or let Gatey pick.");
      return;
    }

    setSubmitting(true);
    setError("");
    try {
      const res = await apiFetch<{ code: GateCode }>("/api/gate-codes", {
        method: "POST",
        body: JSON.stringify({
          label: trimmedLabel || "Guest",
          kind: endsAt ? "temporary" : "ongoing",
          pin: pin || null,
          startsAt: startsAt.toISOString(),
          endsAt: endsAt ? endsAt.toISOString() : null,
          schedule,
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
      const result = await shareOrCopy(
        `${siteName} code`,
        shareText(siteName, code.label, code.pin, code.endsAt, code.schedule, tz, now),
      );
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
          <Note>{codeRuleSummary(created, tz, now)}</Note>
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
        New
        <br />
        code
      </h1>

      <div className="px-6 pt-7">
        <Field
          label="Name"
          hint={expiry === "never" ? "Required" : "Optional"}
          type="text"
          maxLength={80}
          autoComplete="off"
          required={expiry === "never"}
          placeholder="Plumber, gardener, Susan"
          value={label}
          onChange={(e) => setLabel(e.target.value)}
        />
      </div>

      <div role="radiogroup" aria-labelledby="expires-label" className="flex flex-col gap-2 px-6 pt-7">
        <span id="expires-label" className="text-[17px] font-semibold">
          Expires
        </span>
        <Choice name="expires" label="Today" detail="Until midnight" checked={expiry === "today"} onChange={() => setExpiry("today")} />
        <Choice
          name="expires"
          label="7 days"
          detail={`Until ${formatDateTime(weekEnd, { month: "short", day: "numeric" }, tz)}`}
          checked={expiry === "week"}
          onChange={() => setExpiry("week")}
        />
        <Choice
          name="expires"
          label="No end date"
          detail="Until turned off"
          checked={expiry === "never"}
          onChange={() => setExpiry("never")}
        />
        <Choice
          name="expires"
          label="Custom dates"
          detail="Pick start and end"
          checked={expiry === "custom"}
          onChange={() => setExpiry("custom")}
        />
      </div>

      {expiry === "custom" ? (
        <div className="flex flex-col gap-5 px-6 pt-5">
          <Field label="Starts" type="datetime-local" required value={customStart} onChange={(e) => setCustomStart(e.target.value)} />
          <Field label="Ends" type="datetime-local" required value={customEnd} onChange={(e) => setCustomEnd(e.target.value)} />
        </div>
      ) : null}

      <div role="radiogroup" aria-labelledby="hours-label" className="flex flex-col gap-2 px-6 pt-7">
        <span id="hours-label" className="text-[17px] font-semibold">
          Hours
        </span>
        <Choice name="hours" label="Any time" detail="24/7" checked={hours === "anytime"} onChange={() => setHours("anytime")} />
        <Choice
          name="hours"
          label="Weekdays"
          detail="Mon–Fri, 8a–5p"
          checked={hours === "weekdays"}
          onChange={() => setHours("weekdays")}
        />
        <Choice
          name="hours"
          label="Custom hours"
          detail="Pick days and times"
          checked={hours === "custom"}
          onChange={() => setHours("custom")}
        />
      </div>

      {hours === "custom" ? (
        <div className="flex flex-col gap-5 px-6 pt-5">
          <div className="flex flex-col gap-2">
            <span className="text-[17px] font-semibold">Days</span>
            <div className="grid grid-cols-7 gap-1.5">
              {DAY_OPTIONS.map((d) => {
                const active = days.includes(d.id);
                return (
                  <button
                    key={d.id}
                    type="button"
                    aria-label={d.name}
                    aria-pressed={active}
                    onClick={() => toggleDay(d.id)}
                    className={`flex h-12 items-center justify-center rounded-[10px] text-[15px] font-semibold transition ${
                      active
                        ? "border-2 border-action bg-action text-white"
                        : "border border-field-line bg-field text-muted"
                    }`}
                  >
                    {d.letter}
                  </button>
                );
              })}
            </div>
          </div>
          <div className="grid grid-cols-2 gap-3">
            <Field label="From" type="time" required value={startTime} onChange={(e) => setStartTime(e.target.value)} />
            <Field label="Until" type="time" required value={endTime} onChange={(e) => setEndTime(e.target.value)} />
          </div>
        </div>
      ) : null}

      <div className="flex flex-col gap-2 px-6 pt-6">
        {customPinEnabled ? (
          <>
            <Field
              label="Digits"
              hint="4 to 6"
              type="text"
              inputMode="numeric"
              autoComplete="off"
              pattern="\d{4,6}"
              required
              value={customPin}
              onChange={(e) => setCustomPin(e.target.value.replace(/\D/g, "").slice(0, 6))}
              className="pin !text-[20px]"
            />
            <TextAction
              onClick={() => {
                setCustomPinEnabled(false);
                setCustomPin("");
              }}
              className="self-start"
            >
              Let Gatey pick the digits instead
            </TextAction>
          </>
        ) : (
          <div className="flex items-center justify-between gap-2">
            <Note>Gatey picks the digits.</Note>
            <TextAction onClick={() => setCustomPinEnabled(true)}>Choose digits</TextAction>
          </div>
        )}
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
