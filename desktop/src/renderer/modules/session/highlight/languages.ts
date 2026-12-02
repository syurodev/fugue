// The languages the transcript highlights, each loaded on first use so the
// worker holds only the grammars a session actually shows.

type Grammar = () => Promise<unknown>;

const GRAMMARS: Readonly<Record<string, Grammar>> = {
  typescript: () => import("shiki/langs/typescript.mjs"),
  tsx: () => import("shiki/langs/tsx.mjs"),
  javascript: () => import("shiki/langs/javascript.mjs"),
  jsx: () => import("shiki/langs/jsx.mjs"),
  json: () => import("shiki/langs/json.mjs"),
  shellscript: () => import("shiki/langs/shellscript.mjs"),
  go: () => import("shiki/langs/go.mjs"),
  python: () => import("shiki/langs/python.mjs"),
  rust: () => import("shiki/langs/rust.mjs"),
  yaml: () => import("shiki/langs/yaml.mjs"),
  toml: () => import("shiki/langs/toml.mjs"),
  diff: () => import("shiki/langs/diff.mjs"),
  markdown: () => import("shiki/langs/markdown.mjs"),
  html: () => import("shiki/langs/html.mjs"),
  css: () => import("shiki/langs/css.mjs"),
  sql: () => import("shiki/langs/sql.mjs"),
  protobuf: () => import("shiki/langs/protobuf.mjs"),
  c: () => import("shiki/langs/c.mjs"),
  cpp: () => import("shiki/langs/cpp.mjs"),
  java: () => import("shiki/langs/java.mjs"),
};

const ALIASES: Readonly<Record<string, string>> = {
  ts: "typescript",
  js: "javascript",
  mjs: "javascript",
  cjs: "javascript",
  sh: "shellscript",
  bash: "shellscript",
  zsh: "shellscript",
  shell: "shellscript",
  console: "shellscript",
  py: "python",
  rs: "rust",
  yml: "yaml",
  md: "markdown",
  proto: "protobuf",
  "c++": "cpp",
  golang: "go",
  jsonc: "json",
};

/** The grammar id for a fence's info string, or undefined when the language is not one of ours. */
export function grammarFor(lang: string): string | undefined {
  const key = lang.trim().toLowerCase().split(/\s+/)[0] ?? "";
  const id = ALIASES[key] ?? key;
  return id in GRAMMARS ? id : undefined;
}

export function loadGrammar(id: string): Promise<unknown> | undefined {
  return GRAMMARS[id]?.();
}
