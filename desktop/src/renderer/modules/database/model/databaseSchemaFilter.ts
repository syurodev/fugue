// The schema filter of a connection (FUG-291, database.mdx §4): which schemas the tree shows, as the host matches them. An empty filter shows
// everything; an entry is a schema name, `database.name`, or a pattern with `*`.

/** A filter entry with a `*` is a pattern the host matches, not a schema name. */
export const isFilterPattern = (entry: string): boolean => entry.includes("*");

/** Whether `text` matches `pattern`, where `*` stands for any run of characters (the host's glob). */
function globMatch(pattern: string, text: string): boolean {
  const parts = pattern.split("*");
  if (parts.length === 1) return pattern === text;
  if (!text.startsWith(parts[0] ?? "")) return false;
  let at = (parts[0] ?? "").length;
  for (const part of parts.slice(1, -1)) {
    const found = text.indexOf(part, at);
    if (found < 0) return false;
    at = found + part.length;
  }
  const last = parts.at(-1) ?? "";
  return text.length - last.length >= at && text.endsWith(last);
}

/** Whether a schema shows under the filter: an empty filter shows everything; an entry matches the name, or `database.name` when it has a dot. */
export function schemaShown(filter: readonly string[], name: string, database = ""): boolean {
  if (filter.length === 0) return true;
  const qualified = `${database}.${name}`;
  return filter.some((e) => (e.includes(".") && (globMatch(e, qualified) || e === name)) || globMatch(e, name));
}

/** The pattern entries that match a schema, which a checkbox cannot turn off: the pattern has to change. */
export const patternsMatching = (filter: readonly string[], name: string, database = ""): string[] =>
  filter.filter((e) => isFilterPattern(e) && schemaShown([e], name, database));

/**
 * The filter after the user ticks or unticks one schema of the unfiltered list `all`. An empty filter shows everything, so unticking
 * one writes every other as an entry. Pattern entries stay as they are. The filter returns to empty (show all) only when every
 * schema is ticked and no pattern remains: a schema the filter hid is never re-included by ticking another.
 */
export function toggleSchemaFilter(filter: readonly string[], all: readonly string[], name: string, checked: boolean): string[] {
  const patterns = filter.filter(isFilterPattern);
  const names = filter.length === 0 ? [...all] : filter.filter((e) => !isFilterPattern(e));
  const next = checked ? (names.includes(name) ? names : [...names, name]) : names.filter((e) => e !== name);
  const everyShown = all.every((s) => next.includes(s) || patterns.some((p) => schemaShown([p], s)));
  return patterns.length === 0 && everyShown ? [] : [...next, ...patterns];
}
