import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it, vi } from "vitest";
import { effectiveView } from "../../kit/codeBlockModel";
import { MarkdownView } from "./MarkdownView";
import { parseDeclarations } from "./MermaidPreview";
import { type MermaidApi, mermaidThemeVariables, renderMermaid } from "./mermaid";

vi.mock("./highlight/highlightClient", () => ({ useHighlight: () => undefined }));
// The copy button writes to the clipboard on click; a stub that prints its value shows what it would copy.
vi.mock("../../kit/code-block", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../../kit/code-block")>()),
  CodeBlockCopyButton: ({ value }: { value: string }) => createElement("button", { type: "button", "data-copy": encodeURIComponent(value) }),
}));

const render = (text: string, streaming = false) => renderToStaticMarkup(createElement(MarkdownView, { text, streaming, trust: "trusted" }));
const copies = (html: string) => [...html.matchAll(/data-copy="([^"]*)"/g)].map((m) => decodeURIComponent(m[1] ?? ""));

describe("GitHub alerts", () => {
  for (const kind of ["NOTE", "TIP", "IMPORTANT", "WARNING", "CAUTION"]) {
    it(`draws [!${kind}] as an alert with a tone token and without the marker`, () => {
      const html = render(`> [!${kind}]\n> Body of ${kind}`);
      expect(html).toContain(`data-alert="${kind.toLowerCase()}"`);
      expect(html).toContain(`Body of ${kind}`);
      expect(html).not.toContain(`[!${kind}]`);
      expect(html).toMatch(/bg-tone-[a-z]+-bg/);
    });
  }

  it("leaves an ordinary quote and an unknown marker alone", () => {
    expect(render("> plain quote")).not.toContain("data-alert");
    expect(render("> [!NOPE]\n> x")).not.toContain("data-alert");
  });
});

describe("task lists", () => {
  it("draws checked and unchecked boxes", () => {
    const html = render("- [x] done\n- [ ] open");
    expect(html.match(/type="checkbox"/g)).toHaveLength(2);
    expect(html.match(/checked=""/g)).toHaveLength(1);
    expect(html).toContain("disabled");
    expect(html).toContain("contains-task-list");
  });
});

describe("KaTeX math", () => {
  it("renders inline and block math", () => {
    const inline = render("Energy $E = mc^2$ here");
    expect(inline).toContain('class="katex"');
    expect(inline).not.toContain("$E");
    const block = render("$$\n\\frac{a}{b}\n$$");
    expect(block).toContain("katex-display");
  });

  it("keeps literal dollars as text", () => {
    for (const text of ["It costs $100 and $200 today", "Run echo $HOME and $PATH", "Escaped \\$5 and \\$6", "Price: $5.", "`$a$` stays code"]) {
      expect(render(text), text).not.toContain("katex");
    }
    expect(render("It costs $100 and $200 today")).toContain("$100 and $200");
  });

  it("does not run TeX that links out", () => {
    const html = render("$\\href{javascript:alert(1)}{x}$");
    expect(html).toContain("katex");
    expect(html).not.toContain("<a ");
  });
});

describe("Preview | Raw of nested markdown", () => {
  const FENCE = "```markdown\n# Spec\n\n- [x] item\n\n> [!NOTE]\n> inner\n```";

  it("previews as formatted markdown by default, with the toggle, and copies the raw source", () => {
    const html = render(FENCE);
    expect(html).toContain('data-part="view-toggle"');
    expect(html).toContain('aria-pressed="true"');
    expect(html).toContain('data-part="block-preview"');
    expect(html).toContain('data-alert="note"');
    expect(html).toContain("<h3");
    expect(copies(html)).toEqual(["# Spec\n\n- [x] item\n\n> [!NOTE]\n> inner"]);
  });

  it("treats md as markdown and an unfinished fence as plain source", () => {
    expect(render("```md\n# T\n```")).toContain('data-part="block-preview"');
    expect(render("```markdown\n# T", true)).not.toContain('data-part="block-preview"');
  });

  it("stops at maxDepth = 1: a fence inside a preview is plain code", () => {
    const html = render("````markdown\n```markdown\n# deep\n```\n````");
    expect(html.match(/data-part="block-preview"/g)).toHaveLength(1);
    expect(html.match(/data-part="view-toggle"/g)).toHaveLength(1);
    expect(copies(html)).toContain("```markdown\n# deep\n```");
    expect(copies(html)).toContain("# deep");
  });

  it("never builds raw HTML from the nested source", () => {
    const html = render("```markdown\n<script>alert(1)</script>\n<img src=x onerror=alert(1)>\n```");
    expect(html).not.toContain("<script");
    expect(html).not.toContain("<img");
    expect(html).toContain("&lt;img src=x onerror=alert(1)&gt;");
  });

  it("leaves other languages without a toggle", () => {
    expect(render("```go\nfunc main() {}\n```")).not.toContain('data-part="view-toggle"');
  });
});

describe("effectiveView", () => {
  it("defaults to Preview, honours the reader, and forces Raw without a preview or after a failure", () => {
    expect(effectiveView(null, true, false)).toBe("preview");
    expect(effectiveView("raw", true, false)).toBe("raw");
    expect(effectiveView("preview", false, false)).toBe("raw");
    expect(effectiveView("preview", true, true)).toBe("raw");
  });
});

describe("Mermaid", () => {
  const api = (render: MermaidApi["render"]): MermaidApi & { config: Record<string, unknown>[] } => {
    const config: Record<string, unknown>[] = [];
    return { config, initialize: (c) => void config.push(c), render };
  };
  const read = (token: string) => `val(${token})`;

  it("renders the SVG with strict security and theme variables from tokens", async () => {
    const mermaid = api(async () => ({ svg: "<svg></svg>" }));
    const result = await renderMermaid("graph TD; A-->B", async () => mermaid, read);
    expect(result).toEqual({ ok: true, svg: "<svg></svg>" });
    expect(mermaid.config[0]).toMatchObject({ securityLevel: "strict", startOnLoad: false, theme: "base" });
    expect(mermaidThemeVariables(read).primaryTextColor).toBe("val(--fg)");
  });

  it("returns a syntax error as a value instead of throwing", async () => {
    const mermaid = api(async () => {
      throw new Error("Parse error on line 1\nExpecting GRAPH");
    });
    expect(await renderMermaid("not a diagram", async () => mermaid, read)).toEqual({ ok: false, error: "Parse error on line 1" });
  });

  it("returns a load failure as a value too", async () => {
    const result = await renderMermaid("graph TD; A-->B", async () => Promise.reject(new Error("chunk failed")), read);
    expect(result).toEqual({ ok: false, error: "chunk failed" });
  });

  it("shows source with a Preview-unavailable toggle when the preview failed", async () => {
    const { CodeBlock } = await import("../../kit");
    const html = renderToStaticMarkup(createElement(CodeBlock, { code: "bad", language: "mermaid", previewError: "Parse error" }));
    expect(html).toContain("Preview unavailable");
    expect(html).toContain("Preview failed: Parse error");
    expect(html).not.toContain('data-part="block-preview"');
    expect(html).toContain("bad");
  });
});

describe("SVG inline style under the CSP", () => {
  it("splits declarations, keeping ; inside url() and quotes and the important flag", () => {
    expect(parseDeclarations("fill:var(--a);stroke: red !important; background:url(data:image/png;base64,AA);font-family:'a;b'")).toEqual([
      { name: "fill", value: "var(--a)", important: false },
      { name: "stroke", value: "red", important: true },
      { name: "background", value: "url(data:image/png;base64,AA)", important: false },
      { name: "font-family", value: "'a;b'", important: false },
    ]);
    expect(parseDeclarations("")).toEqual([]);
  });
});
