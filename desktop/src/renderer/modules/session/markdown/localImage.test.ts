import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { LocalImageView } from "./LocalImage";

const html = (state: Parameters<typeof LocalImageView>[0]["state"], alt: string | undefined, path: string) =>
  renderToStaticMarkup(createElement(LocalImageView, { state, alt, path }));

describe("local image view (FUG-156)", () => {
  it("draws the image from its blob URL with its size and never from the path", () => {
    const out = html({ status: "ready", url: "blob:app/abc", width: 360, height: 140 }, "chart", "./out/chart.png");
    expect(out).toContain('src="blob:app/abc"');
    expect(out).toContain('alt="chart"');
    expect(out).toContain('width="360"');
    expect(out).not.toContain("out/chart.png");
  });

  it("shows the alt text with a short path when the host refused", () => {
    const out = html({ status: "refused", reason: "path_not_allowed" }, "private notes", "/home/user/Pictures/private/notes.png");
    expect(out).toContain("[image: private notes");
    expect(out).toContain("…/private/notes.png");
    expect(out).not.toContain("<img");
    expect(out).not.toContain("/home/user");
  });

  it("shows only the alt text while loading, and a placeholder when there is no alt", () => {
    const loading = html({ status: "loading" }, "chart", "./out/chart.png");
    expect(loading).toContain("[image: chart]");
    expect(loading).not.toContain("out/chart.png");
    expect(html({ status: "loading" }, undefined, "x.png")).toContain("no description");
  });
});
