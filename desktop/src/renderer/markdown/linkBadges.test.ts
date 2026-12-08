import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it, vi } from "vitest";
import { MarkdownView } from "./MarkdownView";

vi.mock("./highlight/highlightClient", () => ({ useHighlight: () => undefined }));

const render = (text: string, trust: "trusted" | "untrusted" = "trusted", streaming = false) =>
  renderToStaticMarkup(createElement(MarkdownView, { text, trust, streaming }));

const PR = "https://github.com/o/r/pull/11702";

describe("bare links as badges", () => {
  it("draws a pasted address as a badge with a short label, the full address as title, href and hidden text", () => {
    const html = render(`See ${PR} for details.`);
    expect(html).toContain('data-part="link-badge"');
    expect(html).toContain('data-kind="pull-request"');
    expect(html).toContain(`href="${PR}"`);
    expect(html).toContain(`title="${PR}"`);
    expect(html).toContain('target="_blank"');
    expect(html).toContain('rel="noopener noreferrer"');
    expect(html).toContain(">o/r#11702</span>");
    // The label is not selectable and the address is, so copying the text gives the address.
    expect(html).toContain("select-none");
    expect(html).toMatch(/<span class="sr-only" aria-hidden="true">https:\/\/github\.com\/o\/r\/pull\/11702<\/span>/);
  });

  it("draws an autolink in angle brackets and a link whose text is its own address as a badge", () => {
    expect(render(`<${PR}>`)).toContain('data-kind="pull-request"');
    expect(render(`[${PR}](${PR})`)).toContain('data-kind="pull-request"');
    expect(render("https://example.test/")).toContain('data-kind="link"');
  });

  it.each([
    ["https://github.com/o/r/issues/12", "issue", "o/r#12"],
    ["https://github.com/o/r/commit/abc1234def", "commit", "o/r@abc1234"],
    ["https://github.com/o/r", "repository", "o/r"],
    ["https://linear.app/fugue/issue/FUG-123/some-title", "linear", "FUG-123"],
    ["https://acme.atlassian.net/browse/KEY-12", "jira", "KEY-12"],
    ["https://docs.example.com/guide/setup", "link", "docs.example.com/…/setup"],
  ])("labels %s as %s %s", (href, kind, label) => {
    const html = render(`Look at ${href} now`);
    expect(html).toContain(`data-kind="${kind}"`);
    expect(html).toContain(`>${label}</span>`);
  });

  it("keeps the text of a link that has its own text", () => {
    const html = render(`Read [the PR](${PR}) first.`);
    expect(html).not.toContain("link-badge");
    expect(html).toContain(`href="${PR}"`);
    expect(html).toContain(">the PR</a>");
    expect(html).not.toContain("o/r#11702");
    const formatted = render(`[**${PR}**](${PR})`);
    expect(formatted).not.toContain("link-badge");
  });

  it("leaves addresses in code spans and code blocks alone", () => {
    const html = render(`Run \`curl ${PR}\` or \`${PR}\`.\n\n\`\`\`sh\ncurl ${PR}\n\`\`\``);
    expect(html).not.toContain("link-badge");
    expect(html).not.toContain("<a ");
    expect(html).toContain("<code");
  });

  it("does not make a badge of an address the policy refuses", () => {
    for (const href of ["javascript:alert(1)", "file:///etc/passwd", "vscode://file/x", "ftp://example.test/x"]) {
      const html = render(`[${href}](${href})`);
      expect(html).not.toContain("link-badge");
      expect(html).not.toContain("<a ");
      expect(html).toContain(href);
    }
  });

  it("opens mailto addresses as before, without a badge", () => {
    const html = render("[dev@example.test](mailto:dev@example.test)");
    expect(html).not.toContain("link-badge");
    expect(html).toContain('href="mailto:dev@example.test"');
  });

  it("applies the untrusted policy: a public https address is a badge, anything else is plain text", () => {
    expect(render(PR, "untrusted")).toContain('data-kind="pull-request"');
    for (const href of ["http://example.test/x", "https://localhost/x", "https://192.168.0.1/", "https://user:pw@example.test/"]) {
      const html = render(`See ${href} now`, "untrusted");
      expect(html).not.toContain("link-badge");
      expect(html).not.toContain("<a ");
      expect(html).toContain(href);
    }
  });

  it("is a badge in a streaming message too, with the label following the address as it grows", () => {
    expect(render("Open https://github.com/o/r/pull/11", "trusted", true)).toContain(">o/r#11</span>");
    expect(render("Open https://github.com/o/r/pull/11702", "trusted", true)).toContain(">o/r#11702</span>");
    expect(render("Open https://github.com/o/r/pu", "trusted", true)).toContain('data-kind="link"');
  });

  it("works inside a list item, a table cell and a quote", () => {
    const html = render(`- ${PR}\n\n| a |\n| - |\n| ${PR} |\n\n> ${PR}`);
    expect(html.match(/data-part="link-badge"/g)).toHaveLength(3);
  });
});
