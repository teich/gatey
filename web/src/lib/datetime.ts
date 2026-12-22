const DEFAULT_TZ = "America/Los_Angeles";

function parts(value: string | number | Date, timeZone: string) {
  const d = value instanceof Date ? value : new Date(value);
  const ps = new Intl.DateTimeFormat("en-CA", {
    timeZone,
    year: "numeric",
    month: "2-digit",
    day: "2-digit",
    hour: "2-digit",
    minute: "2-digit",
    second: "2-digit",
    hourCycle: "h23",
  }).formatToParts(d);
  const get = (type: Intl.DateTimeFormatPartTypes) => Number(ps.find((p) => p.type === type)?.value || 0);
  return {
    year: get("year"),
    month: get("month"),
    day: get("day"),
    hour: get("hour"),
    minute: get("minute"),
  };
}

export function formatDateTime(
  value: string | number | Date,
  options: Intl.DateTimeFormatOptions,
  timeZone = DEFAULT_TZ,
) {
  const d = value instanceof Date ? value : new Date(value);
  if (Number.isNaN(d.valueOf())) return "";
  return new Intl.DateTimeFormat("en-US", { ...options, timeZone }).format(d);
}

export function dateKey(value: string | number | Date, timeZone = DEFAULT_TZ) {
  const { year, month, day } = parts(value, timeZone);
  return `${year}-${String(month).padStart(2, "0")}-${String(day).padStart(2, "0")}`;
}

export function shiftDateKey(value: string | number | Date, days: number, timeZone = DEFAULT_TZ) {
  const [y, m, d] = dateKey(value, timeZone).split("-").map(Number);
  return new Date(Date.UTC(y, m - 1, d + days)).toISOString().slice(0, 10);
}

export function dateTimeInputValue(value: string | number | Date, timeZone = DEFAULT_TZ) {
  const { year, month, day, hour, minute } = parts(value, timeZone);
  return `${year}-${String(month).padStart(2, "0")}-${String(day).padStart(2, "0")}T${String(hour).padStart(2, "0")}:${String(minute).padStart(2, "0")}`;
}

export function timeInputValue(value: string | number | Date, timeZone = DEFAULT_TZ) {
  const { hour, minute } = parts(value, timeZone);
  return `${String(hour).padStart(2, "0")}:${String(minute).padStart(2, "0")}`;
}

export function dateFromLocalInput(value: string, timeZone = DEFAULT_TZ) {
  const m = /^(\d{4})-(\d{2})-(\d{2})T(\d{2}):(\d{2})$/.exec(value);
  if (!m) return new Date(Number.NaN);
  const [, year, month, day, hour, minute] = m.map(Number);
  const targetWall = Date.UTC(year, month - 1, day, hour, minute);
  let instant = targetWall;
  for (let i = 0; i < 3; i += 1) {
    const actual = parts(instant, timeZone);
    const actualWall = Date.UTC(actual.year, actual.month - 1, actual.day, actual.hour, actual.minute);
    instant += targetWall - actualWall;
  }
  const result = new Date(instant);
  return dateTimeInputValue(result, timeZone) === value ? result : new Date(Number.NaN);
}

export function dateFromTimeInput(value: string, timeZone = DEFAULT_TZ, ref: Date = new Date()) {
  return dateFromLocalInput(`${dateKey(ref, timeZone)}T${value}`, timeZone);
}

export function endOfDay(timeZone = DEFAULT_TZ, ref: Date = new Date(), dayOffset = 0) {
  return dateFromLocalInput(`${shiftDateKey(ref, dayOffset, timeZone)}T23:59`, timeZone);
}

export function spacedPin(pin: string) {
  if (pin.length <= 4) return pin.split("").join(" ");
  return `${pin.slice(0, 3)} ${pin.slice(3)}`;
}

export function formatPhoneNumber(value: string) {
  const digits = value.replace(/\D/g, "");
  if (digits.length === 11 && digits.startsWith("1")) {
    return `(${digits.slice(1, 4)}) ${digits.slice(4, 7)}-${digits.slice(7)}`;
  }
  return value;
}

export function countdownText(until: string, nowMs: number) {
  const mins = Math.max(0, Math.ceil((new Date(until).getTime() - nowMs) / 60_000));
  const hrs = Math.floor(mins / 60);
  const rem = mins % 60;
  if (!hrs) return `${rem} min remaining`;
  if (!rem) return `${hrs} ${hrs === 1 ? "hour" : "hours"} remaining`;
  return `${hrs} hr ${rem} min remaining`;
}
