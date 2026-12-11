import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";

// FUG-265, FE-13: CodeMirror is not in the transcript's bundle path. It is imported by files under kit/codeEditor only, and
// those are reached through dynamic imports, so the bundler puts them in chunks that load when a tab enters Edit.

const KIT_DIR = path.dirname(fileURLToPath(import.meta.url));
const SRC_DIR = path.resolve(KIT_DIR, "..");
const EDITOR_DIR = path.join(KIT_DIR, "codeEditor");

function walk(dir: string): string[] {
  return fs.readdirSync(dir, { withFileTypes: true }).flatMap((e) => {
    const full = path.join(dir, e.name);
    if (e.isDirectory()) return e.name === "gen" || e.name === "fonts" ? [] : walk(full);
    return /\.(ts|tsx)$/.test(e.name) && !/\.test\.tsx?$/.test(e.name) ? [full] : [];
  });
}

const read = (file: string) => fs.readFileSync(file, "utf8");
const staticImport = /(?:^|\n)\s*(?:import|export)\s[^;]*?from\s+["']([^"']+)["']/g;

describe("CodeMirror stays out of the transcript's bundle path", () => {
  const files = walk(SRC_DIR);

  it("is imported only by files under kit/codeEditor", () => {
    const offenders = files
      .filter((f) => !f.startsWith(EDITOR_DIR + path.sep))
      .filter((f) => /["']@codemirror\/|["']@lezer\//.test(read(f)))
      .map((f) => path.relative(SRC_DIR, f));
    expect(offenders).toEqual([]);
  });

  it("is reached from the kit only through dynamic imports", () => {
    const loader = read(path.join(KIT_DIR, "CodeEditor.tsx"));
    const targets = [...loader.matchAll(staticImport)].map((m) => m[1] ?? "");
    expect(targets.filter((t) => t.includes("Impl") || t.includes("panels") || t.includes("languages") || t.includes("theme"))).toEqual([]);
    expect(loader).toMatch(/import\(\s*["']\.\/codeEditor\/CodeEditorImpl["']\s*\)/);
    expect(loader).toMatch(/import\(\s*["']\.\/codeEditor\/CodeCompareImpl["']\s*\)/);
  });

  it("is not imported statically by anything outside the editor's own folder", () => {
    const offenders = files
      .filter((f) => !f.startsWith(EDITOR_DIR + path.sep))
      .filter((f) => [...read(f).matchAll(staticImport)].some((m) => /codeEditor\/(CodeEditorImpl|CodeCompareImpl|panels|languages|theme)/.test(m[1] ?? "")))
      .map((f) => path.relative(SRC_DIR, f));
    expect(offenders).toEqual([]);
  });

  it("language packs are loaded by dynamic import: the grammar list holds descriptions, not parsers", () => {
    const languages = read(path.join(EDITOR_DIR, "languages.ts"));
    expect(languages).toContain("description.load()");
    expect(languages).not.toMatch(/from\s+["']@codemirror\/lang-/);
  });
});
