// Bundles every entry with bun. Electron entries are CJS (main, preload,
// utility); the renderer and its worker are browser ESM.
import { $ } from "bun";
const define = { "process.env.NODE_ENV": '"production"' };
const node = { target: "node" as const, format: "cjs" as const, external: ["electron"], outdir: "dist", naming: "[name].js" };
async function build(c: Parameters<typeof Bun.build>[0]) {
  const r = await Bun.build(c);
  if (!r.success) { console.error(r.logs.join("\n")); process.exit(1); }
}
if (!process.argv.includes("--harness")) {
await build({ ...node, entrypoints: ["src/main/index.ts", "src/utility/main.ts"], naming: { entry: "[dir]/[name].js" } });
await build({ ...node, entrypoints: ["src/preload/index.ts"], naming: "preload.js" });
await build({ target: "browser", format: "esm", define, minify: true, outdir: "dist/renderer", entrypoints: ["src/renderer/index.tsx", "src/renderer/worker.ts"], naming: "[name].js" });
await $`cp src/renderer/index.html dist/renderer/index.html`;
}
await build({ ...node, entrypoints: ["bench/proxy-child.ts"], naming: "bench-proxy-child.js" });
await build({ ...node, entrypoints: ["bench/realhost-check.ts"], naming: "bench-realhost-check.js" });
await build({ ...node, entrypoints: ["bench/node-harness.ts"], naming: "bench-node-harness.js" });
console.log("built");
