import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it, vi } from "vitest";
import { MarkdownEditor, MarkdownTextarea } from "./MarkdownEditor";
import { MarkdownView } from "./MarkdownView";

vi.mock("./highlight/highlightClient", () => ({
  useHighlight: () => [
    [
      { text: "const", role: "keyword" },
      { text: " a = 1;", role: "plain" },
    ],
  ],
}));

const render = (text: string, trust: "trusted" | "untrusted" = "untrusted") => renderToStaticMarkup(createElement(MarkdownView, { text, trust }));

describe("untrusted markdown is safe for text another party wrote (FUG-210)", () => {
  it("shows raw HTML as text and builds no element from it", () => {
    const html = render('<script>alert(1)</script>\n\n<img src="https://evil.test/p.png" onerror="x()">\n\n<iframe src="https://evil.test"></iframe>');
    expect(html).not.toContain("<script");
    expect(html).not.toContain("<iframe");
    expect(html).not.toContain("<img");
    expect(html).toContain("&lt;script&gt;");
  });

  it("never issues a request for an image: remote, local or data", () => {
    for (const src of ["https://example.com/a.png", "/etc/passwd", "file:///etc/passwd", "data:image/png;base64,AAAA", "./rel.png"]) {
      const html = render(`![diagram](${src})`);
      expect(html).not.toContain("<img");
      expect(html).not.toContain("src=");
      expect(html).not.toContain('data-part="local-image');
      expect(html).toContain("[image: diagram]");
    }
  });

  it("links only to public https addresses, and opens them in a new window with no opener", () => {
    const ok = render("[docs](https://example.com/page)");
    expect(ok).toContain('href="https://example.com/page"');
    expect(ok).toContain('rel="noopener noreferrer"');
    expect(ok).toContain('target="_blank"');
    for (const href of ["javascript:alert(1)", "http://example.com", "https://localhost/x", "https://192.168.0.1/", "file:///etc/passwd", "mailto:a@b.c"]) {
      const html = render(`[click](${href})`);
      expect(html).not.toContain("<a ");
      expect(html).toContain("click");
    }
  });

  it("draws the same components as trusted text: highlighted fences, file badges, alerts, tables", () => {
    const text = "```ts\nconst a = 1;\n```\n\nsee `internal/git/git.go:270`\n\n> [!NOTE]\n> careful\n\n| a | b |\n| - | - |\n| 1 | 2 |";
    const untrusted = render(text);
    expect(untrusted).toContain("<table");
    expect(untrusted).toContain('data-part="file-badge"');
    expect(untrusted).toContain('data-alert="note"');
    expect(untrusted).toContain("keyword");
    expect(untrusted).toContain('data-slot="code-block"');
    expect(untrusted).toBe(render(text, "trusted"));
  });

  it("previews a markdown fence with the same distrust: the nested text loads no image either", () => {
    const html = render("```markdown\n![x](https://example.com/a.png)\n```");
    expect(html).not.toContain("<img");
  });

  it("renders inline and block math in both modes", () => {
    for (const trust of ["trusted", "untrusted"] as const) {
      const html = render("Inline $x^2$ and\n\n$$\\frac{a}{b}$$", trust);
      expect(html).toContain('class="katex"');
      expect(html).toContain("<mfrac>");
    }
  });

  it("still gives trusted text its remote images and local previews", () => {
    expect(render("![chart](https://example.com/a.png)", "trusted")).toContain("<img");
    const local = render("![shot](/tmp/shot.png)", "trusted");
    expect(local).toContain('data-part="local-image-fallback"');
    expect(local).not.toContain("<script");
  });
});

describe("markdown editor keeps the text as typed (FUG-210)", () => {
  const ODD = "# T\r\n\r\n```md\r\n<!-- fugue:entry -->\r\n```\r\n\ttabbed  \r\nno final newline";

  it("shows the value unchanged and hands the typed text back unchanged", () => {
    const seen: string[] = [];
    const el = MarkdownTextarea({ value: ODD, onChange: (v) => seen.push(v), minRows: 6 });
    const props = el.props as { value: string; rows: number; onChange: (e: { target: { value: string } }) => void };
    expect(props.value).toBe(ODD);
    expect(props.rows).toBe(6);
    for (const typed of [`${ODD}x`, "", "  \n", "é\u0000\r"]) props.onChange({ target: { value: typed } });
    expect(seen).toEqual([`${ODD}x`, "", "  \n", "é\u0000\r"]);
  });

  it("renders the Write tab with the text in the area, and a Preview tab", () => {
    const html = renderToStaticMarkup(createElement(MarkdownEditor, { value: "# Title\n\nbody", onChange: () => undefined, "aria-label": "Body", minRows: 4 }));
    expect(html).toContain("# Title");
    expect(html).toContain('aria-label="Body"');
    expect(html).toContain("Write");
    expect(html).toContain("Preview");
  });
});
