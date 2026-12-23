import * as chrono from "chrono-node";
import {
  addDays,
  addWeeks,
  differenceInCalendarISOWeeks,
  isSameDay,
  parseISO,
  startOfToday,
  subDays,
  subWeeks,
} from "date-fns";

export const MONTH_NAMES = [
  "January",
  "February",
  "March",
  "April",
  "May",
  "June",
  "July",
  "August",
  "September",
  "October",
  "November",
  "December",
] as const;

export const DAY_NAMES = [
  "Sunday",
  "Monday",
  "Tuesday",
  "Wednesday",
  "Thursday",
  "Friday",
  "Saturday",
] as const;

export const DATE_REGEX = /^(\d{4})-(\d{2})-(\d{2})$/;
export const WEEK_REGEX = /^(\d{4})-W(\d{2})$/;

export function isValidDateString(dateString: string): boolean {
  if (!DATE_REGEX.test(dateString)) return false;
  const parsed = Date.parse(dateString);
  if (Number.isNaN(parsed)) return false;
  const date = new Date(dateString);
  return toDateStringUTC(date) === dateString;
}

export function isValidWeekString(weekString: string): boolean {
  const match = weekString.match(WEEK_REGEX);
  if (!match) return false;
  const week = Number(match[2]);
  if (week < 1 || week > 53) return false;
  return !Number.isNaN(parseISO(weekString).getTime());
}

export function isValidUnixTimestamp(value: string): boolean {
  const timestamp = Number(value);
  if (Number.isNaN(timestamp) || !Number.isFinite(timestamp)) return false;
  if (timestamp <= 0) return false;
  return Number.isInteger(timestamp) && Number.isInteger(new Date(timestamp).getTime());
}

export function toDateString(date: Date): string {
  const year = date.getFullYear();
  const month = String(date.getMonth() + 1).padStart(2, "0");
  const day = String(date.getDate()).padStart(2, "0");
  return `${year}-${month}-${day}`;
}

export function toDateStringUTC(date: Date): string {
  const year = date.getUTCFullYear();
  const month = String(date.getUTCMonth() + 1).padStart(2, "0");
  const day = String(date.getUTCDate()).padStart(2, "0");
  return `${year}-${month}-${day}`;
}

export function toWeekString(date: Date): string {
  // Compute ISO week year and week number using UTC midnight
  const utc = new Date(Date.UTC(date.getFullYear(), date.getMonth(), date.getDate()));
  const dayNum = utc.getUTCDay() || 7;
  utc.setUTCDate(utc.getUTCDate() + 4 - dayNum);
  const yearStart = new Date(Date.UTC(utc.getUTCFullYear(), 0, 1));
  const weekNo = Math.ceil(((utc.getTime() - yearStart.getTime()) / 86400000 + 1) / 7);
  return `${utc.getUTCFullYear()}-W${String(weekNo).padStart(2, "0")}`;
}

export function formatDate(
  dateString: string,
  { excludeDayOfWeek = false, alwaysIncludeYear = false } = {},
): string {
  const date = new Date(dateString);
  const currentYear = new Date().getFullYear();
  const month = MONTH_NAMES[date.getUTCMonth()].slice(0, 3);
  const day = date.getUTCDate();
  let formattedDate = `${month} ${day}`;
  if (!excludeDayOfWeek) {
    formattedDate = `${DAY_NAMES[date.getUTCDay()].slice(0, 3)}, ${formattedDate}`;
  }
  if (alwaysIncludeYear || date.getUTCFullYear() !== currentYear) {
    formattedDate += `, ${date.getUTCFullYear()}`;
  }
  return formattedDate;
}

export function formatDateDistance(dateString: string, referenceDate = new Date()): string {
  const now = referenceDate;
  const nowUtc = new Date(Date.UTC(now.getFullYear(), now.getMonth(), now.getDate()));
  const then = new Date(dateString);

  if (isSameDay(nowUtc, then)) return "Today";
  if (isSameDay(addDays(nowUtc, 1), then)) return "Tomorrow";
  if (isSameDay(subDays(nowUtc, 1), then)) return "Yesterday";

  const diffDays = Math.round((then.getTime() - nowUtc.getTime()) / 86400000);
  if (diffDays < 0) return `${Math.abs(diffDays)} days ago`;
  return `In ${diffDays} days`;
}

export function formatWeek(weekString: string): string {
  const match = weekString.match(WEEK_REGEX);
  if (!match) {
    throw new Error(`Invalid week string: ${weekString}`);
  }
  const [, year, week] = match;
  return `Week ${Number(week)} (${year})`;
}

export function formatWeekDistance(weekString: string, referenceDate = startOfToday()): string {
  const weekDate = parseISO(weekString);
  const weeksDiff = differenceInCalendarISOWeeks(weekDate, referenceDate);

  if (weeksDiff === 0) return "This week";
  if (weeksDiff === 1) return "Next week";
  if (weeksDiff === -1) return "Last week";
  if (weeksDiff < 0) return `${Math.abs(weeksDiff)} weeks ago`;
  return `In ${weeksDiff} weeks`;
}

export function getNextBirthday(date: Date, referenceDate = new Date()): Date {
  const currentYear = referenceDate.getFullYear();
  const next = new Date(Date.UTC(currentYear, date.getUTCMonth(), date.getUTCDate()));
  const todayUtc = new Date(
    Date.UTC(referenceDate.getFullYear(), referenceDate.getMonth(), referenceDate.getDate()),
  );
  if (next.getTime() < todayUtc.getTime()) {
    next.setUTCFullYear(currentYear + 1);
  }
  return next;
}

export function resolveRelativeDate(value: string, referenceDate = new Date()): string {
  const normalized = value.trim().toLowerCase();
  const today = new Date(
    referenceDate.getFullYear(),
    referenceDate.getMonth(),
    referenceDate.getDate(),
  );

  if (normalized === "today") return toDateString(today);
  if (normalized === "tomorrow") return toDateString(addDays(today, 1));
  if (normalized === "yesterday") return toDateString(subDays(today, 1));
  if (normalized === "this week") return toWeekString(today);
  if (normalized === "next week") return toWeekString(addWeeks(today, 1));
  if (normalized === "last week") return toWeekString(subWeeks(today, 1));

  if (isValidDateString(value.trim()) || isValidWeekString(value.trim())) {
    return value.trim();
  }

  return value;
}

export function resolveNaturalDate(input: string, referenceDate = new Date()): string | null {
  const trimmed = input.trim();
  if (!trimmed) return null;
  if (isValidDateString(trimmed)) return trimmed;

  const rel = resolveRelativeDate(trimmed, referenceDate);
  if (isValidDateString(rel)) return rel;

  const parsed = chrono.parseDate(trimmed, referenceDate);
  if (!parsed) return null;
  return toDateString(parsed);
}

export function resolveNaturalWeek(input: string, referenceDate = new Date()): string | null {
  const trimmed = input.trim();
  if (!trimmed) return null;
  if (isValidWeekString(trimmed)) return trimmed;

  const rel = resolveRelativeDate(trimmed, referenceDate);
  if (isValidWeekString(rel)) return rel;

  if (isValidDateString(trimmed)) {
    const [y, m, d] = trimmed.split("-").map(Number);
    return toWeekString(new Date(y, m - 1, d));
  }

  const parsed = chrono.parseDate(trimmed, referenceDate);
  if (!parsed) return null;
  return toWeekString(parsed);
}
