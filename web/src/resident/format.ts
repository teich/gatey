import type { CodeSchedule } from "../api/generated/CodeSchedule";
import type { GateCode } from "../api/generated/GateCode";
import type { GateCodeWithUsage } from "../api/generated/GateCodeWithUsage";
import type { Weekday } from "../api/generated/Weekday";
import { dateKey, formatDateTime } from "../lib/datetime";

const WEEKDAYS_ORDER: Weekday[] = ["mon", "tue", "wed", "thu", "fri", "sat", "sun"];
const DAY_SHORT: Record<Weekday, string> = {
  sun: "Sun",
  mon: "Mon",
  tue: "Tue",
  wed: "Wed",
  thu: "Thu",
  fri: "Fri",
  sat: "Sat",
};

/** "9:08 AM" */
export function clock(value: string | number | Date, tz: string) {
  return formatDateTime(value, { hour: "numeric", minute: "2-digit" }, tz);
}

/** "9:08 AM" if it is today, otherwise "Dec 19". */
export function dayOrClock(value: string | number | Date, tz: string, nowMs: number) {
  if (dateKey(value, tz) === dateKey(nowMs, tz)) return clock(value, tz);
  return formatDateTime(value, { month: "short", day: "numeric" }, tz);
}

/** "midnight" for an end-of-day time today, "9:30 PM" for another time today, otherwise "Dec 28". */
export function untilText(value: string, tz: string, nowMs: number) {
  if (dateKey(value, tz) !== dateKey(nowMs, tz)) {
    return formatDateTime(value, { month: "short", day: "numeric" }, tz);
  }
  const hm = formatDateTime(value, { hour: "2-digit", minute: "2-digit", hourCycle: "h23" }, tz);
  return hm === "23:59" ? "midnight" : clock(value, tz);
}

/** "08:00" -> "8a", "17:30" -> "5:30p" */
function compactTime(hhmm: string) {
  const [hStr, mStr] = hhmm.split(":");
  const h = Number(hStr);
  const m = Number(mStr);
  if (Number.isNaN(h) || Number.isNaN(m)) return hhmm;
  const suffix = h >= 12 ? "p" : "a";
  const h12 = h % 12 === 0 ? 12 : h % 12;
  return m === 0 ? `${h12}${suffix}` : `${h12}:${String(m).padStart(2, "0")}${suffix}`;
}

function formatDays(days: Weekday[]) {
  const set = new Set(days);
  const ordered = WEEKDAYS_ORDER.filter((d) => set.has(d));
  if (ordered.length === 7) return "Daily";
  if (ordered.length === 5 && ordered.every((d) => d !== "sat" && d !== "sun")) return "Weekdays";
  if (ordered.length === 2 && set.has("sat") && set.has("sun")) return "Weekends";

  // Compact contiguous run of 3+ days (e.g. Mon–Thu)
  const indices = ordered.map((d) => WEEKDAYS_ORDER.indexOf(d));
  const contiguous =
    indices.length >= 3 && indices.every((idx, i) => i === 0 || idx === indices[i - 1] + 1);
  if (contiguous) {
    return `${DAY_SHORT[ordered[0]]}–${DAY_SHORT[ordered[ordered.length - 1]]}`;
  }
  return ordered.map((d) => DAY_SHORT[d]).join(", ");
}

/** "Weekdays 8a–5p", "Mon, Wed, Fri 7:30a–4p", or null when 24/7. */
export function formatSchedule(schedule: CodeSchedule | null | undefined): string | null {
  if (!schedule || schedule.days.length === 0) return null;
  const days = formatDays(schedule.days);
  if (schedule.startTime === "00:00" && schedule.endTime === "23:59") {
    return days;
  }
  return `${days} ${compactTime(schedule.startTime)}–${compactTime(schedule.endTime)}`;
}

export type CodeState = "active" | "upcoming" | "expired" | "cancelled";

export function classifyCode(code: Pick<GateCode, "disabledAt" | "startsAt" | "endsAt">, nowMs: number): CodeState {
  if (code.disabledAt) return "cancelled";
  if (new Date(code.startsAt).getTime() > nowMs) return "upcoming";
  if (code.endsAt && new Date(code.endsAt).getTime() < nowMs) return "expired";
  return "active";
}

export function isCodeCurrent(code: Pick<GateCode, "disabledAt" | "startsAt" | "endsAt">, nowMs: number) {
  const st = classifyCode(code, nowMs);
  return st === "active" || st === "upcoming";
}

function uses(n: number) {
  return `${n} ${n === 1 ? "use" : "uses"}`;
}

/** One terse line under a code's name on the list screen. */
export function codeDetail(code: GateCodeWithUsage, tz: string, nowMs: number) {
  const state = classifyCode(code, nowMs);
  if (state === "cancelled") return `Turned off ${dayOrClock(code.disabledAt!, tz, nowMs)}`;
  if (state === "expired") return code.endsAt ? `Ended ${dayOrClock(code.endsAt, tz, nowMs)}` : "Ended";

  const sched = formatSchedule(code.schedule);
  if (state === "upcoming") {
    const start = formatDateTime(code.startsAt, { month: "short", day: "numeric", hour: "numeric", minute: "2-digit" }, tz);
    return sched ? `${sched} · starts ${start}` : `Starts ${start}`;
  }

  const used = code.lastUsedAt
    ? code.endsAt
      ? `used ${dayOrClock(code.lastUsedAt, tz, nowMs)}`
      : `${dayOrClock(code.lastUsedAt, tz, nowMs)} · ${uses(code.useCount)}`
    : code.lastUseKnown
      ? "unused"
      : "";

  if (code.endsAt) {
    const until = `Until ${untilText(code.endsAt, tz, nowMs)}`;
    if (sched) return `${sched} · until ${untilText(code.endsAt, tz, nowMs)}`;
    return used ? `${until} · ${used}` : until;
  }

  const prefix = sched ?? "Any time";
  return used ? `${prefix} · ${used}` : prefix;
}

/** Plain-English rule sentence for confirmation & detail sheets. */
export function codeRuleSummary(
  code: Pick<GateCode, "startsAt" | "endsAt" | "schedule">,
  tz: string,
  nowMs: number,
) {
  const parts: string[] = [];
  const startsFuture = new Date(code.startsAt).getTime() > nowMs + 60_000;
  if (startsFuture) {
    parts.push(
      `Starts ${formatDateTime(code.startsAt, { month: "short", day: "numeric", hour: "numeric", minute: "2-digit" }, tz)}.`,
    );
  }
  const sched = formatSchedule(code.schedule);
  if (sched && code.endsAt) {
    parts.push(`Works ${sched}, until ${untilText(code.endsAt, tz, nowMs)}.`);
  } else if (sched) {
    parts.push(`Works ${sched}. No end date.`);
  } else if (code.endsAt) {
    parts.push(`Works any time until ${untilText(code.endsAt, tz, nowMs)}.`);
  } else {
    parts.push("Works any time. No end date.");
  }
  return parts.join(" ");
}
