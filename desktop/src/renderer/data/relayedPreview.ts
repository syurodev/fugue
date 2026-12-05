// A relayed vendor approval carries the vendor's tool input verbatim as compact JSON in `detail`
// (interaction §7, v0.16). The card shows the command or file path of that input for reading; the
// full input is never replaced, only hidden behind "Show full" (vendor-runtime VR-05).

const PREVIEW_FIELDS = ["command", "file_path"] as const;

/** The command or file path inside a JSON tool input, or undefined when there is none to show. */
export function relayedInputPreview(detail: string): string | undefined {
  let parsed: unknown;
  try {
    parsed = JSON.parse(detail);
  } catch {
    return undefined;
  }
  if (typeof parsed !== "object" || parsed === null || Array.isArray(parsed)) return undefined;
  const fields = parsed as Record<string, unknown>;
  for (const name of PREVIEW_FIELDS) {
    const value = fields[name];
    if (typeof value === "string" && value.trim() !== "") return value;
  }
  return undefined;
}
