export type ClassValue = string | false | null | undefined;

/**
 * Joins truthy class names with single spaces.
 */
export function cn(...values: ClassValue[]): string {
  let out = "";
  for (const value of values) {
    if (!value) continue;
    out = out ? `${out} ${value}` : value;
  }
  return out;
}
