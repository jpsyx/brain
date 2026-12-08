/**
 * Whether a value is present, for filtering `undefined` out of an array while
 * keeping the element type.
 *
 * @param value The value to test.
 * @returns True when the value is not `undefined`.
 */
export function isDefined<T>(value: T | undefined): value is T {
  return value !== undefined;
}
