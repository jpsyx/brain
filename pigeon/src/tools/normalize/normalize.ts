/**
 * Accepts `P2`, `p 2`, and `2` as `p2`. Small models vary the spelling, and a
 * rejected argument costs a whole extra model call.
 *
 * @param value The raw argument.
 * @returns The normalized priority, or the value untouched when it is not a
 *   string.
 */
export function normalizePriority(value: unknown): unknown {
  if (typeof value !== "string") {
    return value;
  }
  const compact = value.trim().toLowerCase().replace(/\s+/g, "");
  return /^[0-4]$/.test(compact) ? `p${compact}` : compact;
}

/**
 * Accepts `In Progress` and `not-started` as `in_progress` and `not_started`.
 *
 * @param value The raw argument.
 * @returns The normalized status, or the value untouched when it is not a
 *   string.
 */
export function normalizeStatus(value: unknown): unknown {
  if (typeof value !== "string") {
    return value;
  }
  return value.trim().toLowerCase().replace(/[\s-]+/g, "_");
}

/**
 * Applies a normalizer to each named field of an arguments object.
 *
 * @param options The raw tool arguments (`value`) and a normalizer per field
 *   name.
 * @returns A new object, or the input untouched when it is not an object.
 */
export function normalizeFields(options: {
  value: unknown;
  normalizers: Readonly<Record<string, (value: unknown) => unknown>>;
}): unknown {
  const { value: args, normalizers } = options;
  if (typeof args !== "object" || args === null || Array.isArray(args)) {
    return args;
  }
  const normalized: Record<string, unknown> = { ...args };
  Object.entries(normalizers).forEach(([field, normalize]) => {
    if (field in normalized) {
      normalized[field] = normalize(normalized[field]);
    }
  });
  return normalized;
}
