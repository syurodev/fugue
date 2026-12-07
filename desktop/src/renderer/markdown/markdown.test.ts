import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it, vi } from "vitest";
import { MarkdownView } from "./MarkdownView";

vi.mock("./highlight/highlightClient", () => ({ useHighlight: () => undefined }));

const render = (text: string, streaming = false) => renderToStaticMarkup(createElement(MarkdownView, { text, streaming, trust: "trusted" }));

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
  it("shows a public https image lazily, without a referrer", () => {
    const html = render("![diagram](https://example.test/p.png)");
    expect(html).toContain("<img");
    expect(html).toContain('src="https://example.test/p.png"');
    expect(html).toContain('loading="lazy"');
    expect(html).toContain('referrerPolicy="no-referrer"');
    expect(html).toContain('alt="diagram"');
  });

  it.each([
    "http://example.test/p.png",
    "data:image/png;base64,AAAA",
    "javascript:alert(1)",
    "https://192.168.1.1/p.png",
    "https://[::1]/p.png",
    "https://localhost/p.png",
    "https://169.254.169.254/latest",
    "https://user:pass@example.test/p.png",
    "/local.png",
    "./local.png",
    "a.png",
    "~/a.png",
    "file:///tmp/p.png",
  ])("shows alt text and never renders an img tag for %s", (src) => {
    const html = render(`![alt text](${src})`);
    expect(html).not.toContain("<img");
    expect(html).toContain("alt text");
  });
});

describe("local image paths (FUG-156)", () => {
  // Outside a host-backed session the host is not asked: the path is shown in short form, exactly as written.
  it.each([
    ["./out/chart.png", "out/chart.png"],
    ["/tmp/shot.png", "…/tmp/shot.png"],
    ["file:///tmp/my%20shot.png", "…/tmp/my shot.png"],
    ["../up/x.png", "…/up/x.png"],
  ])("keeps %s as the path the host would be asked about", (src, shown) => {
    const html = render(`![alt text](${src})`);
    expect(html).not.toContain("<img");
    expect(html).toContain("alt text");
    expect(html).toContain(shown);
    expect(html).not.toContain("fugue-local");
  });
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
