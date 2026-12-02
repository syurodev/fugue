import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it, vi } from "vitest";
import { Markdown } from "./Markdown";

vi.mock("../highlight/highlightClient", () => ({ useHighlight: () => undefined }));

const render = (text: string, streaming = false) => renderToStaticMarkup(createElement(Markdown, { text, streaming }));

describe("markdown structure", () => {
  it("renders structure as elements, headings from h3", () => {
    const html = render("# Top\n\n## Head\n\n- one\n- two\n\n1. a\n\n| h1 | h2 |\n| - | - |\n| x | y |\n\n`code` and **bold**");
    expect(html).not.toContain("<h1");
    expect(html).not.toContain("<h2");
    expect(html).toContain("<h3");
    expect(html).toContain("<ul");
    expect(html).toContain("<ol");
    expect(html).toContain("<table");
    expect(html).toContain("bold</");
    expect(html).toMatch(/font-semibold/);
    expect(html).toContain("<code");
  });

  it("turns tabs in code into spaces and draws a file path as a file badge", () => {
    expect(render("```\na\tb\n```")).not.toContain("\t");
    expect(render("see `internal/git/git.go:270-285`")).toContain('data-part="file-badge"');
  });

  it("renders a fence through the code block shell, with the language as its title", () => {
    const html = render("```ts\nconst a = 1;\n```");
    expect(html).toContain('data-slot="code-block"');
    expect(html).toContain("const a = 1;");
  });

  it("renders a half-written message while it streams", () => {
    expect(render("Some **bold", true)).toContain("bold");
  });
});

describe("links", () => {
  it.each(["https://example.test/x", "http://example.test/x", "mailto:dev@example.test"])("makes %s a link that opens outside the window", (href) => {
    const html = render(`[click](${href})`);
    expect(html).toContain(`href="${href}"`);
    expect(html).toContain('target="_blank"');
    expect(html).toContain('rel="noopener noreferrer"');
  });

  it.each(["javascript:alert(1)", "file:///etc/passwd", "data:text/html,x", "vscode://file/x", "app://app/index.html", "/relative/path"])(
    "does not make %s a link",
    (href) => {
      const html = render(`[click](${href})`);
      expect(html).not.toContain("<a ");
      expect(html).not.toContain("href=");
      expect(html).toContain("click");
    },
  );
});

describe("images", () => {
  it("shows an https image lazily, without a referrer", () => {
    const html = render("![diagram](https://example.test/p.png)");
    expect(html).toContain("<img");
    expect(html).toContain('src="https://example.test/p.png"');
    expect(html).toContain('loading="lazy"');
    expect(html).toContain('referrerPolicy="no-referrer"');
    expect(html).toContain('alt="diagram"');
  });

  it.each(["http://example.test/p.png", "data:image/png;base64,AAAA", "file:///tmp/p.png", "javascript:alert(1)", "/local.png"])(
    "never shows an image from %s",
    (src) => {
      expect(render(`![alt text](${src})`)).not.toContain("<img");
    },
  );
});

describe("raw HTML", () => {
  it("never becomes DOM", () => {
    const html = render(
      [
        "<script>alert(1)</script>",
        "",
        '<iframe src="https://example.test"></iframe>',
        "",
        "<img src=x onerror=alert(1)>",
        "",
        "inline <b onclick=alert(1)>bold</b> and <style>p{}</style>",
        "",
        '<div id="x">block</div>',
      ].join("\n"),
    );
    for (const tag of ["<script", "<iframe", "<img", "<style", "<div id", "<b "]) expect(html).not.toContain(tag);
  });
});
