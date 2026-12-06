import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { AvatarBadge } from "./avatar";
import { GRAPH_PRO_OPTIONS } from "./GraphCanvas";

const markup = (children?: string) => renderToStaticMarkup(createElement(AvatarBadge, null, children));

describe("AvatarBadge", () => {
  it("sits outside the avatar corner on a surface-coloured ring, so it never covers the initials", () => {
    for (const html of [markup(), markup("cl")]) {
      expect(html).toContain("-right-1");
      expect(html).toContain("-bottom-1");
      expect(html).toContain("ring-2");
      expect(html).toContain("ring-surface-base");
      expect(html).not.toMatch(/\bright-0\b|\bbottom-0\b/);
    }
  });

  it("renders a childless badge as a sized status dot", () => {
    const html = markup();
    expect(html).toContain('data-variant="dot"');
    expect(html).toContain("group-data-[size=sm]/avatar:size-2.5");
  });

  it("renders a labelled badge as a pill sized by its text, with a legible minimum", () => {
    const html = markup("cl");
    expect(html).toContain('data-variant="label"');
    expect(html).toContain("min-w-3.5");
    expect(html).toContain(">cl<");
    expect(html).not.toContain("avatar:size-");
  });
});

describe("GraphCanvas", () => {
  it("hides the React Flow attribution watermark", () => {
    expect(GRAPH_PRO_OPTIONS.hideAttribution).toBe(true);
  });
});
