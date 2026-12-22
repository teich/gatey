import type { GateCodeWithUsage } from "../api/generated/GateCodeWithUsage";
import { dateKey, formatDateTime } from "../lib/datetime";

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

export type TempState = "active" | "upcoming" | "expired" | "cancelled";

export function classifyTemp(code: GateCodeWithUsage, nowMs: number): TempState {
  if (code.disabledAt) return "cancelled";
  if (new Date(code.startsAt).getTime() > nowMs) return "upcoming";
  if (code.endsAt && new Date(code.endsAt).getTime() < nowMs) return "expired";
  return "active";
}

function uses(n: number) {
  return `${n} ${n === 1 ? "use" : "uses"}`;
}

/** One terse line under a code's name. */
export function codeDetail(code: GateCodeWithUsage, tz: string, nowMs: number) {
  const used = code.lastUsedAt ? `used ${dayOrClock(code.lastUsedAt, tz, nowMs)}` : code.lastUseKnown ? "unused" : "";
  if (code.kind === "temporary") {
    const state = classifyTemp(code, nowMs);
    if (state === "cancelled") return `Cancelled ${dayOrClock(code.disabledAt!, tz, nowMs)}`;
    if (state === "expired") return code.endsAt ? `Ended ${dayOrClock(code.endsAt, tz, nowMs)}` : "Ended";
    if (state === "upcoming") {
      return `Starts ${formatDateTime(code.startsAt, { month: "short", day: "numeric", hour: "numeric", minute: "2-digit" }, tz)}`;
    }
    const until = code.endsAt ? `Until ${untilText(code.endsAt, tz, nowMs)}` : "Active";
    return used ? `${until} · ${used}` : until;
  }
  if (code.lastUsedAt) {
    return `${dayOrClock(code.lastUsedAt, tz, nowMs)} · ${uses(code.useCount)} in ${code.usageWindowDays} days`;
  }
  return code.lastUseKnown ? `Unused in ${code.usageWindowDays} days` : "No usage recorded";
}
