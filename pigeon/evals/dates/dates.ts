const WEEKDAYS = [
  "sunday",
  "monday",
  "tuesday",
  "wednesday",
  "thursday",
  "friday",
  "saturday",
] as const;

/**
 * A local date as `YYYY-MM-DD`.
 *
 * @param date The date.
 * @returns The ISO date.
 */
export function isoDate(date: Date): string {
  const pad = (value: number): string => {
    return String(value).padStart(2, "0");
  };
  return `${date.getFullYear()}-${pad(date.getMonth() + 1)}-${pad(date.getDate())}`;
}

/**
 * The date a number of days away, at local noon so a clock change never
 * moves it to a neighbouring day.
 *
 * @param options The starting date and how many days to add. Negative goes
 *   back.
 * @returns The new date.
 */
export function addDays(options: { date: Date; days: number }): Date {
  const { date, days } = options;
  return new Date(date.getFullYear(), date.getMonth(), date.getDate() + days, 12);
}

/**
 * The weekday's name in lower case, as a person would type it.
 *
 * @param date The date.
 * @returns For example `friday`.
 */
export function weekdayName(date: Date): string {
  return WEEKDAYS[date.getDay()] ?? "sunday";
}
