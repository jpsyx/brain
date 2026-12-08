const WEEKDAYS = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"] as const;

/**
 * A brain listing with its blank lines and trailing spaces removed.
 *
 * @param text brain's plain output.
 * @returns The lines worth sending to the model.
 */
export function compactListing(text: string): string[] {
  return text
    .split("\n")
    .map((line) => {
      return line.trimEnd();
    })
    .filter((line) => {
      return line !== "";
    });
}

/**
 * Joins lines, cutting at a maximum and saying what was cut and what to do.
 *
 * @param options The lines, the maximum, and the advice when cut.
 * @returns The text for the model.
 */
export function capLines(options: {
  lines: readonly string[];
  max: number;
  hint: string;
}): string {
  const { lines, max, hint } = options;
  if (lines.length <= max) {
    return lines.join("\n");
  }
  const cut = lines.length - max;
  return [...lines.slice(0, max), `(${cut} more lines not shown. ${hint})`].join("\n");
}

/**
 * A due date with its weekday, so a date that landed on the wrong day is
 * visible to the model and to the person.
 *
 * @param due `YYYY-MM-DD`, or null for no due date.
 * @returns For example `due Fri 2026-12-11`.
 */
export function formatDue(due: string | null): string {
  if (due === null) {
    return "no due date";
  }
  const match = /^(\d{4})-(\d{2})-(\d{2})$/.exec(due);
  if (match === null) {
    return `due ${due}`;
  }
  const day = new Date(
    Date.UTC(Number(match[1]), Number(match[2]) - 1, Number(match[3])),
  ).getUTCDay();
  return `due ${WEEKDAYS[day]} ${due}`;
}
