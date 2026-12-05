// A relayed vendor approval carries the vendor's tool input verbatim as compact JSON in `detail`
// (interaction §7, v0.16). The card shows the command or file path of that input for reading; the
// full input is never replaced, only hidden behind "Show full" (vendor-runtime VR-05). Keys match
// exactly, the same as the host's header summary.

const PREVIEW_KEYS = ["command", "file_path"] as const;

export type RelayedPreviewKind = (typeof PREVIEW_KEYS)[number];

export interface RelayedPreview {
  readonly kind: RelayedPreviewKind;
  readonly value: string;
  /** The other fields of the input, which the preview does not show. */
  readonly hiddenFieldCount: number;
}

function parseObject(detail: string): Record<string, unknown> | undefined {
  let parsed: unknown;
  try {
    parsed = JSON.parse(detail);
  } catch {
    return undefined;
  }
  if (typeof parsed !== "object" || parsed === null || Array.isArray(parsed)) return undefined;
  return parsed as Record<string, unknown>;
}

/** The command or file path inside a JSON tool input, or undefined when there is none to show. */
export function relayedInputPreview(detail: string): RelayedPreview | undefined {
  const fields = parseObject(detail);
  if (!fields) return undefined;
  for (const kind of PREVIEW_KEYS) {
    if (!Object.hasOwn(fields, kind)) continue;
    const value = fields[kind];
    if (typeof value === "string" && value.trim() !== "") {
      return { kind, value, hiddenFieldCount: Object.keys(fields).length - 1 };
    }
  }
  return undefined;
}

export interface RelayedCardPreview {
  readonly commandPreview: string | undefined;
  /** The verbatim input behind a shortened preview; undefined when the preview already is the input. */
  readonly fullInput: string | undefined;
  readonly hiddenFieldCount: number;
  readonly language: "sh" | "text" | "json";
}

/** What a card shows for the detail (or else the body) of a pending request. */
export function relayedCardPreview(detail: string, body: string): RelayedCardPreview {
  const preview = detail ? relayedInputPreview(detail) : undefined;
  if (preview) {
    return {
      commandPreview: preview.value,
      fullInput: detail,
      hiddenFieldCount: preview.hiddenFieldCount,
      language: preview.kind === "command" ? "sh" : "text",
    };
  }
  const shown = detail || body || undefined;
  return {
    commandPreview: shown,
    fullInput: undefined,
    hiddenFieldCount: 0,
    language: detail && parseObject(detail) ? "json" : "text",
  };
}
