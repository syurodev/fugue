import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";

// Enforces the import table of the renderer layout contract (base-doc H-60 §4).

const RENDERER_DIR = path.dirname(fileURLToPath(import.meta.url));
const SRC_DIR = path.resolve(RENDERER_DIR, "..");

function walk(dir: string): string[] {
  const out: string[] = [];
  for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
    const full = path.join(dir, entry.name);
    if (entry.isDirectory()) {
      if (entry.name === "fonts" || entry.name === "__screenshots__" || entry.name === "node_modules") continue;
      out.push(...walk(full));
    } else if (/\.(ts|tsx)$/.test(entry.name)) {
      out.push(full);
    }
  }
  return out;
}

const IMPORT_RE = /(?:^|\n)\s*(?:import|export)\s+(?:type\s+)?(?:[^"';]*?\sfrom\s+)?["']([^"']+)["']|import\(\s*["']([^"']+)["']\s*\)/g;

function importsOf(text: string): string[] {
  const out: string[] = [];
  for (const m of text.matchAll(IMPORT_RE)) {
    const spec = m[1] ?? m[2];
    if (spec) out.push(spec);
  }
  return out;
}

/** A resolved import target as a src-relative path with forward slashes, or the bare package name. */
function resolveTarget(file: string, spec: string): { rel: string } | { pkg: string } {
  if (spec.startsWith("@/")) return { rel: spec.slice(2) };
  if (!spec.startsWith(".")) return { pkg: spec };
  return {
    rel: path
      .relative(SRC_DIR, path.resolve(path.dirname(file), spec))
      .split(path.sep)
      .join("/"),
  };
}

type Area = "kit" | "slot" | "data" | "frame" | "rpc" | "gen" | "shared" | "module" | "registry" | "markdown" | "other";

function areaOfRel(rel: string): { area: Area; module?: string } {
  const parts = rel.split("/");
  if (parts[0] === "kit") return { area: "kit" };
  if (parts[0] === "gen") return { area: "gen" };
  if (parts[0] === "shared") return { area: "shared" };
  if (parts[0] !== "renderer") return { area: "other" };
  switch (parts[1]) {
    case "slot":
      return { area: "slot" };
    case "data":
      return { area: "data" };
    case "frame":
      return { area: "frame" };
    case "markdown":
      return { area: "markdown" };
    case "rpc":
      return { area: "rpc" };
    case "modules":
      if (parts[2] === "registry" || parts[2] === "registry.ts") return { area: "registry" };
      return { area: "module", module: parts[2] };
    default:
      return { area: "other" };
  }
}

const isBaseUi = (pkg: string) => pkg.startsWith("@base-" + "ui");

function violationsFor(file: string, text: string): string[] {
  const rel = path.relative(SRC_DIR, file).split(path.sep).join("/");
  const from = areaOfRel(rel);
  const bad: string[] = [];
  for (const spec of importsOf(text)) {
    const target = resolveTarget(file, spec);
    const fail = (why: string) => bad.push(`${rel} imports ${spec}: ${why}`);
    if ("pkg" in target) {
      if (isBaseUi(target.pkg) && from.area !== "kit") fail("Base UI only inside kit/");
      continue;
    }
    const to = areaOfRel(target.rel);
    if (from.area === "kit" && (target.rel.startsWith("renderer") || to.area === "gen")) fail("kit/ must not import renderer/ or gen/");
    if (from.area === "module") {
      if (to.area === "module" && to.module !== from.module) fail("a module must not import another module");
      if (to.area === "frame" || to.area === "rpc" || to.area === "gen" || to.area === "shared" || to.area === "registry")
        fail(`a module must not import ${to.area}/`);
      if (to.area === "markdown" && target.rel !== "renderer/markdown" && target.rel !== "renderer/markdown/index")
        fail("a module imports markdown/ only through its index");
      if (to.area === "data" && target.rel !== "renderer/data" && target.rel !== "renderer/data/index") fail("a module imports data/ only through its index");
    }
    if (from.area === "frame") {
      if (to.area === "module") fail("frame/ sees modules only through modules/registry.ts");
    }
    // The shared markdown view serves modules, so it must not reach back into any of them or into the frame.
    if (from.area === "markdown" && (to.area === "frame" || to.area === "module" || to.area === "registry" || to.area === "slot" || to.area === "rpc"))
      fail(`markdown/ must not import ${to.area}/`);
    if (from.area === "slot" && (to.area === "frame" || to.area === "module" || to.area === "registry" || to.area === "data"))
      fail(`slot/ must not import ${to.area}/`);
    if (from.area === "data" && (to.area === "frame" || to.area === "module" || to.area === "registry" || to.area === "slot"))
      fail(`data/ must not import ${to.area}/`);
  }
  return bad;
}

describe("renderer import structure", () => {
  const files = walk(SRC_DIR).filter((f) => !f.includes(`${path.sep}gen${path.sep}`));

  it("scans the whole source tree", () => {
    expect(files.length).toBeGreaterThan(50);
    expect(files.some((f) => f.includes(`${path.sep}modules${path.sep}`))).toBe(true);
  });

  it("follows the import table", () => {
    const violations = files.flatMap((f) => violationsFor(f, fs.readFileSync(f, "utf8")));
    expect(violations).toEqual([]);
  });

  it("registry.ts imports only module index files", () => {
    const registry = path.join(RENDERER_DIR, "modules", "registry.ts");
    const bad = importsOf(fs.readFileSync(registry, "utf8")).filter((spec) => spec.startsWith("./") && !/^\.\/[a-z]+$/.test(spec));
    expect(bad).toEqual([]);
  });

  it("detects forbidden edges (the rules bite)", () => {
    const at = (rel: string) => path.join(SRC_DIR, rel);
    expect(violationsFor(at("renderer/modules/inbox/A.tsx"), 'import x from "../tasks/B";')).toHaveLength(1);
    expect(violationsFor(at("renderer/modules/inbox/A.tsx"), 'import x from "../../frame/types";')).toHaveLength(1);
    expect(violationsFor(at("renderer/modules/inbox/A.tsx"), `import x from "${"@base-"}ui/react/dialog";`)).toHaveLength(1);
    expect(violationsFor(at("renderer/modules/inbox/A.tsx"), 'import { x } from "../../../kit";\nimport { y } from "../../slot";')).toEqual([]);
    expect(violationsFor(at("renderer/frame/A.tsx"), 'import x from "../modules/inbox/InboxSlot";')).toHaveLength(1);
    expect(violationsFor(at("renderer/frame/A.tsx"), 'import x from "../modules/registry";')).toEqual([]);
    expect(violationsFor(at("renderer/slot/A.ts"), 'import x from "../frame/types";')).toHaveLength(1);
    expect(violationsFor(at("renderer/data/A.ts"), 'import x from "../slot";')).toHaveLength(1);
    expect(violationsFor(at("kit/A.tsx"), 'import x from "../renderer/data";')).toHaveLength(1);
    expect(violationsFor(at("renderer/markdown/A.tsx"), 'import x from "../modules/session/transcript/SessionContext";')).toHaveLength(1);
    expect(violationsFor(at("renderer/modules/memory/A.tsx"), 'import x from "../../markdown/MarkdownView";')).toHaveLength(1);
    expect(violationsFor(at("renderer/modules/memory/A.tsx"), 'import { MarkdownView } from "../../markdown";')).toEqual([]);
  });
});
