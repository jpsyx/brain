import { Type } from "typebox";
import type { TUnsafe } from "typebox";

/**
 * A string that must be one of a fixed list, as the plain
 * `{ type: "string", enum: [...] }` schema every model provider accepts.
 * TypeBox's own union of literals becomes `anyOf`, which some providers and
 * small models handle badly. pi's `StringEnum` emits the same schema, but its
 * type does not combine with TypeBox's `Static`, so optional enum fields
 * would be typed as required and unknown.
 *
 * @param values The allowed strings.
 * @param options An optional description for the model.
 * @returns The schema, typed as the union of the values and carrying the
 *   `enum` it emits.
 */
export function stringEnum<const Values extends readonly string[]>(
  values: Values,
  options: { description?: string } = {},
): TUnsafe<Values[number]> & { enum: Values[number][] } {
  const allowed = [...values];
  return Object.assign(Type.Unsafe<Values[number]>({ type: "string", enum: allowed, ...options }), {
    enum: allowed,
  });
}
