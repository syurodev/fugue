// Orchestrates one Electron benchmark run:
//   bun run bench -- --variant=B --scenario=S1 [--p.items=2000,10000]
// It starts fakehost on a private socket, launches Electron (sandbox stays on),
// waits for the result JSON and always cleans up both processes.
import { spawn, type ChildProcess } from "node:child_process";
import { existsSync, mkdirSync } from "node:fs";
import path from "node:path";

const arg = (k: string, d: string) => process.argv.find((a) => a.startsWith(`--${k}=`))?.split("=").slice(1).join("=") ?? d;
const variant = arg("variant", "B");
const scenario = arg("scenario", "S1");
const root = process.cwd();
const sock = `/tmp/fugue-spike-electron-${process.pid}.sock`;
const out = path.join(root, "results", `electron-${variant}${process.env.FLUSH_MODE === "leading" ? "lead" : ""}-${scenario}${arg("tag", "")}.json`);
const extra = process.argv.filter((a) => a.startsWith("--p."));
mkdirSync(path.join(root, "results"), { recursive: true });

const children = new Set<ChildProcess>();
const kill = () => children.forEach((c) => c.kill("SIGKILL"));
process.on("exit", kill);
process.on("SIGINT", () => process.exit(130));

function fakehost(flags: string[] = []): ChildProcess {
  const c = spawn(path.join(root, "bin-fakehost"), ["--socket", sock, ...flags], { stdio: "ignore" });
  children.add(c);
  return c;
}

let fh = fakehost(scenario === "S5" ? ["--crash-after", "6000"] : []);
if (scenario === "S5") {
  // The host kills itself abruptly (SIGKILL); bring it back after a pause.
  fh.once("exit", () => setTimeout(() => fakehost(), 500));
}
await new Promise((r) => setTimeout(r, 400));

const electronBin = (await import("electron")).default as unknown as string;
if (!existsSync(electronBin)) throw new Error("electron binary missing; run `bun install`");
const el = spawn(electronBin, ["." , `--variant=${variant}`, `--scenario=${scenario}`, `--socket=${sock}`, `--out=${out}`, ...extra], { stdio: "inherit", cwd: root });
children.add(el);
const code = await new Promise<number | null>((r) => el.once("exit", r));
kill();
console.log(code === 0 && existsSync(out) ? `result: ${out}` : `electron exited with ${code}; no result written`);
process.exit(code === 0 ? 0 : 1);
