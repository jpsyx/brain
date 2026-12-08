import { describe, expect, it } from "vitest";
import { addDays, isoDate, weekdayName } from "./dates.ts";

const SUNDAY = new Date(2026, 11, 6, 16, 58);

describe("eval date helpers", () => {
  it("formats a local date as YYYY-MM-DD", () => {
    expect(isoDate(SUNDAY)).toBe("2026-12-06");
    expect(isoDate(new Date(2027, 0, 4))).toBe("2027-01-04");
  });

  it("adds days across a month and a year", () => {
    expect(isoDate(addDays({ date: SUNDAY, days: 5 }))).toBe("2026-12-11");
    expect(isoDate(addDays({ date: SUNDAY, days: 26 }))).toBe("2027-01-01");
    expect(isoDate(addDays({ date: SUNDAY, days: -5 }))).toBe("2026-12-01");
  });

  it("names the weekday in lower case", () => {
    expect(weekdayName(SUNDAY)).toBe("sunday");
    expect(weekdayName(addDays({ date: SUNDAY, days: 5 }))).toBe("friday");
  });
});
