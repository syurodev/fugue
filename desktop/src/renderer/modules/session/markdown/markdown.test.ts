import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it, vi } from "vitest";
import { Markdown } from "./Markdown";

vi.mock("../highlight/highlightClient", () => ({ useHighlight: () => undefined }));

const render = (text: string, streaming = false) => renderToStaticMarkup(createElement(Markdown, { text, streaming }));

describe("markdown structure", () => {
  it("renders structure as elements, headings from h3, and styles all tags with kit tokens", () => {
    const html = render(
      [
        "# Top",
        "",
        "## Head",
        "",
        "Paragraph with `code` and **bold**, *italic*, ~~removed~~.",
        "",
        "> Quoted note",
        "",
        "---",
        "",
        "- one",
        "- two",
        "",
        "1. first",
        "2. second",
        "",
        "| h1 | h2 |",
        "| - | - |",
        "| x | y |",
      ].join("\n"),
    );
    expect(html).not.toContain("<h1");
    expect(html).not.toContain("<h2");
    expect(html).toContain("<h3");
    expect(html).toContain("<p class=");
    expect(html).toContain("<ul");
    expect(html).toContain("list-outside");
    expect(html).toContain("<ol");
    expect(html).toContain("<li");
    expect(html).toContain("<blockquote");
    expect(html).toContain("<hr");
    expect(html).toContain("overflow-x-auto");
    expect(html).toContain("<table");
    expect(html).toContain("<thead");
    expect(html).toContain("<tbody");
    expect(html).toContain("<tr");
    expect(html).toContain("<th");
    expect(html).toContain("<td");
    expect(html).toContain("border-border-subtle");
    expect(html).toContain("text-prose");
    expect(html).toContain("<strong");
    expect(html).toContain("bold</");
    expect(html).toMatch(/font-semibold/);
    expect(html).toContain("<em");
    expect(html).toContain("<del");
    expect(html).toContain("<code");
    // No Streamdown default classes remain.
    expect(html).not.toContain("bg-sidebar");
    expect(html).not.toContain("bg-muted");
    expect(html).not.toContain("list-inside");
    expect(html).not.toContain("data-streamdown=");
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
