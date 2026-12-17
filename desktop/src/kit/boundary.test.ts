import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";

const KIT_DIR = path.dirname(fileURLToPath(import.meta.url));
const SRC_DIR = path.resolve(KIT_DIR, "..");

function walkTsFiles(dir: string): string[] {
  const out: string[] = [];
  for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
    const full = path.join(dir, entry.name);
    if (entry.isDirectory()) {
      if (entry.name === "gen" || entry.name === "fonts" || entry.name === "__screenshots__") continue;
      out.push(...walkTsFiles(full));
    } else if (entry.isFile() && /\.(ts|tsx)$/.test(entry.name)) {
      out.push(full);
    }
  }
  return out;
}

describe("UI kit boundary and CSP invariants", () => {
  it("forbids importing @base-ui outside src/kit/", () => {
    const allFiles = walkTsFiles(SRC_DIR);
    const nonKitFiles = allFiles.filter((file) => !file.startsWith(KIT_DIR + path.sep));
    expect(nonKitFiles.length).toBeGreaterThan(0);

    const violations: string[] = [];
    for (const file of nonKitFiles) {
      const text = fs.readFileSync(file, "utf8");
      if (/from\s+["']@base-ui(?:-components)?\//.test(text) || /import\s+["']@base-ui(?:-components)?\//.test(text)) {
        violations.push(path.relative(SRC_DIR, file));
      }
    }
    expect(violations).toEqual([]);
  });

  it("forbids importing @xyflow outside src/kit/", () => {
    const nonKitFiles = walkTsFiles(SRC_DIR).filter((file) => !file.startsWith(KIT_DIR + path.sep));
    const violations = nonKitFiles.filter((file) => /from\s+["']@xyflow\//.test(fs.readFileSync(file, "utf8"))).map((file) => path.relative(SRC_DIR, file));
    expect(violations).toEqual([]);
  });

  it("keeps kit source files free of raw hex colors, external URLs, and dangerouslySetInnerHTML", () => {
    const kitFiles = walkTsFiles(KIT_DIR).filter((file) => !file.endsWith(".test.ts"));
    expect(kitFiles.length).toBeGreaterThan(0);

    const hexViolations: string[] = [];
    const urlViolations: string[] = [];
    const htmlViolations: string[] = [];

    for (const file of kitFiles) {
      const text = fs.readFileSync(file, "utf8");
      const rel = path.relative(KIT_DIR, file);
      if (/#[0-9a-fA-F]{3,8}\b/.test(text)) hexViolations.push(rel);
      if (/https?:\/\//i.test(text)) urlViolations.push(rel);
      if (text.includes("dangerouslySetInnerHTML")) htmlViolations.push(rel);
    }

    expect(hexViolations).toEqual([]);
    expect(urlViolations).toEqual([]);
    expect(htmlViolations).toEqual([]);
  });

  it("bundles local Inter and JetBrains Mono font files with licenses and zero external URLs in tokens.css", () => {
    const tokensCss = fs.readFileSync(path.join(KIT_DIR, "tokens.css"), "utf8");
    expect(tokensCss).not.toMatch(/https?:\/\//i);
    expect(tokensCss).toContain('@import "tailwindcss";');
    expect(tokensCss).toContain("@theme inline");
    expect(tokensCss).toContain("--color-background: var(--canvas-bg);");
    expect(tokensCss).toContain("--color-foreground: var(--fg);");
    expect(tokensCss).toContain("--shadow-md: var(--shadow-float);");
    expect(tokensCss).toContain("--text-sm: 12px;");

    const fontFiles = fs.readdirSync(path.join(KIT_DIR, "fonts"));
    expect(fontFiles).toContain("Inter-Regular.ttf");
    expect(fontFiles).toContain("Inter-Medium.ttf");
    expect(fontFiles).toContain("JetBrainsMono-Regular.ttf");
    expect(fontFiles).toContain("Inter-OFL.txt");
    expect(fontFiles).toContain("JetBrainsMono-OFL.txt");
  });

  describe("renderer source rules (H-60 §10)", () => {
    const RENDERER_DIR = path.join(SRC_DIR, "renderer");
    // Tests and test fixtures are not product code; they may name forbidden strings.
    const rendererFiles = walkTsFiles(RENDERER_DIR).filter((file) => !/\.test\.tsx?$/.test(file) && !file.includes(`${path.sep}testing${path.sep}`));
    const offenders = (test: (text: string, rel: string) => boolean): string[] =>
      rendererFiles.filter((file) => test(fs.readFileSync(file, "utf8"), path.relative(RENDERER_DIR, file))).map((file) => path.relative(SRC_DIR, file));

    it("scans renderer source", () => {
      expect(rendererFiles.length).toBeGreaterThan(20);
    });

    it("has no raw colour literals", () => {
      expect(offenders((text) => /#[0-9a-fA-F]{3,8}\b/.test(text) || /\b(?:rgba?|hsla?)\(/.test(text))).toEqual([]);
    });

    it("makes no network request itself: only the host sends to a user's URL (FUG-352)", () => {
      const network =
        /(?<![\w$.])fetch\s*\(|\b(?:window|globalThis|self)\s*\.\s*fetch\b|\bXMLHttpRequest\b|\bWebSocket\b|\bEventSource\b|\bsendBeacon\b|from\s+["'](?:node:)?(?:https?|net|tls|dgram)["']/;
      const scanned = [...rendererFiles, ...walkTsFiles(path.join(SRC_DIR, "kit")).filter((f) => !/\.test\.tsx?$/.test(f))];
      expect(scanned.filter((file) => network.test(fs.readFileSync(file, "utf8"))).map((file) => path.relative(SRC_DIR, file))).toEqual([]);
    });

    it("never injects HTML", () => {
      expect(offenders((text) => text.includes("dangerouslySetInnerHTML") || /\.innerHTML\b/.test(text))).toEqual([]);
    });

    it("never calls createPortal", () => {
      expect(offenders((text) => text.includes("createPortal"))).toEqual([]);
    });

    it("listens to keydown on window or document only inside frame/", () => {
      expect(
        offenders((text, rel) => !rel.startsWith(`frame${path.sep}`) && /(?:window|document)\s*\.\s*addEventListener\(\s*["']keydown["']/.test(text)),
      ).toEqual([]);
    });

    it("uses no z-* class except z-sticky", () => {
      expect(offenders((text) => /(?:^|[\s"'`:])-?z-(?!sticky\b)[\w[(]/.test(text))).toEqual([]);
    });

    it("never imports Base UI", () => {
      expect(offenders((text) => /["']@base-ui/.test(text))).toEqual([]);
    });
  });
});
