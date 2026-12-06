import { useEffect, useRef, useState } from "react";
import { type MermaidResult, renderMermaid } from "./mermaid";

type MermaidState = { readonly status: "pending" } | ({ readonly status: "done" } & MermaidResult);

/** The theme the document wears; a change of it redraws the diagram with the new tokens. */
function useThemeKey(): string {
  const [key, setKey] = useState(() => document.documentElement.getAttribute("data-theme") ?? "");
  useEffect(() => {
    const observer = new MutationObserver(() => setKey(document.documentElement.getAttribute("data-theme") ?? ""));
    observer.observe(document.documentElement, { attributes: true, attributeFilter: ["data-theme", "class"] });
    return () => observer.disconnect();
  }, []);
  return key;
}

/** Draws `source` once `enabled` (the fence is complete) and again when the theme changes. */
export function useMermaid(source: string, enabled: boolean): MermaidState {
  const theme = useThemeKey();
  const [state, setState] = useState<MermaidState>({ status: "pending" });
  // biome-ignore lint/correctness/useExhaustiveDependencies: the theme is read from the document inside renderMermaid; its key only triggers the redraw
  useEffect(() => {
    if (!enabled) return;
    let cancelled = false;
    void renderMermaid(source).then((result) => {
      if (!cancelled) setState({ status: "done", ...result });
    });
    return () => {
      cancelled = true;
    };
  }, [source, enabled, theme]);
  return state;
}

/** `a: b; c: d !important` as name/value pairs; a `;` inside parentheses or quotes belongs to the value. */
export function parseDeclarations(css: string): { name: string; value: string; important: boolean }[] {
  const out: { name: string; value: string; important: boolean }[] = [];
  let depth = 0;
  let quote = "";
  let start = 0;
  const push = (end: number) => {
    const part = css.slice(start, end);
    const colon = part.indexOf(":");
    start = end + 1;
    if (colon < 1) return;
    const value = part.slice(colon + 1).trim();
    const important = /\s*!important$/i.test(value);
    out.push({ name: part.slice(0, colon).trim(), value: important ? value.replace(/\s*!important$/i, "") : value, important });
  };
  for (let i = 0; i < css.length; i++) {
    const ch = css[i];
    if (quote) quote = ch === quote ? "" : quote;
    else if (ch === '"' || ch === "'") quote = ch;
    else if (ch === "(") depth++;
    else if (ch === ")") depth = Math.max(0, depth - 1);
    else if (ch === ";" && depth === 0) push(i);
  }
  push(css.length);
  return out;
}

/**
 * Mermaid's SVG carries a <style> element and style attributes; the page's CSP (`style-src 'self'`) refuses both as
 * markup. The CSSOM is allowed, so the rules move to an adopted stylesheet and each style attribute to element.style
 * before the SVG enters the page. Mermaid has sanitized the diagram already (`securityLevel: "strict"`).
 */
function mountSvg(host: HTMLElement, svg: string): CSSStyleSheet | null {
  const doc = new DOMParser().parseFromString(svg, "image/svg+xml");
  const root = doc.documentElement;
  if (root.nodeName.toLowerCase() !== "svg" || doc.querySelector("parsererror")) {
    host.replaceChildren();
    return null;
  }
  const css = [...root.querySelectorAll("style")].map((node) => node.textContent ?? "").join("\n");
  for (const node of root.querySelectorAll("style, script, foreignObject")) node.remove();
  for (const node of [root, ...root.querySelectorAll("[style]")]) {
    const inline = node.getAttribute("style");
    if (inline === null) continue;
    node.removeAttribute("style");
    // `style.cssText =` counts as inline style for the CSP; setProperty does not.
    for (const { name, value, important } of parseDeclarations(inline)) (node as SVGElement).style.setProperty(name, value, important ? "important" : "");
  }
  let sheet: CSSStyleSheet | null = null;
  if (css) {
    sheet = new CSSStyleSheet();
    sheet.replaceSync(css);
    document.adoptedStyleSheets = [...document.adoptedStyleSheets, sheet];
  }
  const svgEl = document.importNode(root, true) as unknown as SVGElement;
  svgEl.removeAttribute("width");
  svgEl.style.maxWidth = "100%";
  svgEl.style.height = "auto";
  host.replaceChildren(svgEl);
  return sheet;
}

export function MermaidSvg({ svg, label }: { readonly svg: string; readonly label: string }) {
  const ref = useRef<HTMLDivElement>(null);
  useEffect(() => {
    const host = ref.current;
    if (!host) return;
    const sheet = mountSvg(host, svg);
    return () => {
      if (sheet) document.adoptedStyleSheets = document.adoptedStyleSheets.filter((s) => s !== sheet);
    };
  }, [svg]);
  return <div ref={ref} role="img" aria-label={label} data-part="mermaid" className="flex min-w-0 justify-center" />;
}
