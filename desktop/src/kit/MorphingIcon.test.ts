import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { InputGroupButton } from "./input-group";
import { MORPH_ICONS, MorphingIcon } from "./MorphingIcon";
import { PromptComposer } from "./PromptComposer";

function countSvgs(html: string): number {
  return (html.match(/<svg\b/g) ?? []).length;
}

describe("MorphingIcon", () => {
  it("renders valid SVG paths for all state-changing icon definitions", () => {
    for (const [name, node] of Object.entries(MORPH_ICONS)) {
      const html = renderToStaticMarkup(createElement(MorphingIcon, { icon: node }));
      expect(html, name).toContain("<svg");
      expect(html, name).toContain("<path");
      expect(html, name).toContain('aria-hidden="true"');
    }
  });
});

describe("InputGroupButton icon-only busy state", () => {
  it("renders only the spinner (and not the child icon) when size is icon-sm and busy is true", () => {
    const html = renderToStaticMarkup(
      createElement(InputGroupButton, { size: "icon-sm", busy: true, "aria-label": "Send prompt" }, createElement(MorphingIcon, { icon: MORPH_ICONS.send })),
    );
    expect(html).toContain("lucide-loader-circle");
    expect(html).toContain('aria-busy="true"');
    expect(countSvgs(html)).toBe(1);
  });

  it("renders only the child icon (and no spinner) when size is icon-sm and busy is false", () => {
    const html = renderToStaticMarkup(
      createElement(InputGroupButton, { size: "icon-sm", busy: false, "aria-label": "Send prompt" }, createElement(MorphingIcon, { icon: MORPH_ICONS.send })),
    );
    expect(html).not.toContain("lucide-loader-circle");
    expect(countSvgs(html)).toBe(1);
  });

  it("renders only the spinner in PromptComposer when sending is true", () => {
    const html = renderToStaticMarkup(
      createElement(PromptComposer, {
        value: "hello",
        onValueChange: () => undefined,
        onSubmit: () => undefined,
        sending: true,
      }),
    );
    expect(html).toContain('aria-label="Send prompt"');
    expect(html).toContain("lucide-loader-circle");
    expect(countSvgs(html)).toBe(1);
  });
});
