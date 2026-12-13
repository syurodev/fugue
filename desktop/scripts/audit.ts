// Run with bun from desktop/ (task audit-desktop): audits bun.lock with
// `bun audit --json` and applies audit-allowlist.json (policy: auditCheck.ts).
import { spawnSync } from "node:child_process";
import fs from "node:fs";
import { evaluate, parseAllowlist, parseAudit } from "./auditCheck";

const allowlistPath = new URL("../audit-allowlist.json", import.meta.url);

// bun audit exits 1 when it finds advisories, so the exit code alone says
// nothing; a registry failure prints no JSON and is caught by the parser.
const run = spawnSync("bun", ["audit", "--json"], { encoding: "utf8", maxBuffer: 64 * 1024 * 1024 });
if (run.error) throw run.error;
const stdout = run.stdout.trim() === "" && run.status === 0 ? "{}" : run.stdout;

try {
  const advisories = parseAudit(stdout);
  const allowlist = parseAllowlist(fs.readFileSync(allowlistPath, "utf8"));
  const problems = evaluate(advisories, allowlist, new Date().toISOString().slice(0, 10));
  if (problems.length > 0) {
    for (const p of problems) console.error(`audit: ${p}`);
    process.exit(1);
  }
  console.log(`audit: ${advisories.length} high or critical advisories, all allowlisted and unexpired`);
} catch (err) {
  console.error(`audit: ${(err as Error).message}`);
  if (run.stderr) console.error(run.stderr.trim());
  process.exit(1);
}
