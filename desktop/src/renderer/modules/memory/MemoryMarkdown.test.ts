import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { MemoryMarkdown } from "./MemoryMarkdown";

const render = (text: string) => renderToStaticMarkup(createElement(MemoryMarkdown, { text }));

describe("memory markdown is safe for untrusted entries (FUG-210)", () => {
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

  it("renders structure: headings below the slot title, lists, code and tables", () => {
    const html = render("# Title\n\n- one\n- two\n\n`inline`\n\n```ts\nconst a = 1;\n```\n\n| a | b |\n| - | - |\n| 1 | 2 |");
    expect(html).not.toContain("<h1");
    expect(html).toContain("<h3");
    expect(html).toContain("<ul");
    expect(html).toContain("<pre");
    expect(html).toContain("const a = 1;");
    expect(html).toContain("<table");
  });
});
