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
});
