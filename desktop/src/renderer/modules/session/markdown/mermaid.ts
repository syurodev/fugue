// Mermaid previews (FUG-202). The library loads on first use, so a transcript without a diagram never pays for it,
// and every failure (a syntax error, a missing library) comes back as a value for the code block to fall back on.

export interface MermaidApi {
  initialize(config: Record<string, unknown>): void;
  render(id: string, source: string): Promise<{ svg: string }>;
}

export type MermaidLoader = () => Promise<MermaidApi>;

export type MermaidResult = { readonly ok: true; readonly svg: string } | { readonly ok: false; readonly error: string };

const defaultLoader: MermaidLoader = async () => (await import("mermaid")).default as unknown as MermaidApi;

// Plain colour tokens only: Mermaid parses these values itself and cannot read a `color-mix()`.
const THEME_TOKENS = {
  surfaceBase: "--surface-base",
  surfaceRaised: "--surface-raised",
  surfaceTinted: "--surface-tinted",
  fg: "--fg",
  fgMuted: "--fg-muted",
  fgSubtle: "--fg-subtle",
  accent: "--palette-blue",
} as const;

export type ThemeReader = (token: string) => string;

const readFromDocument: ThemeReader = (token) => getComputedStyle(document.documentElement).getPropertyValue(token).trim();

/** Mermaid `themeVariables` built from the kit tokens, so a diagram follows light and dark mode. */
export function mermaidThemeVariables(read: ThemeReader = readFromDocument): Record<string, string> {
  const t = (key: keyof typeof THEME_TOKENS) => read(THEME_TOKENS[key]);
  return {
    background: t("surfaceBase"),
    primaryColor: t("surfaceRaised"),
    primaryTextColor: t("fg"),
    primaryBorderColor: t("fgSubtle"),
    secondaryColor: t("surfaceTinted"),
    tertiaryColor: t("surfaceTinted"),
    lineColor: t("fgMuted"),
    textColor: t("fg"),
    mainBkg: t("surfaceRaised"),
    nodeBorder: t("fgSubtle"),
    clusterBkg: t("surfaceTinted"),
    clusterBorder: t("fgSubtle"),
    edgeLabelBackground: t("surfaceBase"),
    titleColor: t("fg"),
    noteBkgColor: t("surfaceTinted"),
    noteTextColor: t("fg"),
    actorBkg: t("surfaceRaised"),
    actorTextColor: t("fg"),
    signalColor: t("fgMuted"),
    signalTextColor: t("fg"),
    labelBoxBkgColor: t("surfaceRaised"),
    labelTextColor: t("fg"),
    activationBkgColor: t("surfaceTinted"),
    git0: t("accent"),
  };
}

let sequence = 0;

/** Renders one diagram. `strict` security makes Mermaid sanitize labels and refuse click handlers and scripts. */
export async function renderMermaid(source: string, load: MermaidLoader = defaultLoader, read: ThemeReader = readFromDocument): Promise<MermaidResult> {
  try {
    const mermaid = await load();
    mermaid.initialize({
      startOnLoad: false,
      securityLevel: "strict",
      theme: "base",
      themeVariables: mermaidThemeVariables(read),
      // Mermaid draws labels as HTML by default; SVG text keeps the output free of foreignObject.
      suppressErrorRendering: true,
      htmlLabels: false,
      flowchart: { htmlLabels: false },
    });
    sequence += 1;
    const { svg } = await mermaid.render(`fugue-mermaid-${sequence}`, source);
    return { ok: true, svg };
  } catch (cause) {
    return {
      ok: false,
      error: cause instanceof Error ? cause.message.split("\n")[0] || "Mermaid could not draw this diagram" : "Mermaid could not draw this diagram",
    };
  }
}
