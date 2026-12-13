// The policy of the desktop dependency audit (FUG-304, SSH-E17): the output of
// `bun audit --json` is checked against audit-allowlist.json. A high or
// critical advisory fails unless a reviewed entry covers it; an expired entry
// fails; an entry that matches no advisory any more fails, so the list cannot
// rot. Pure functions only: scripts/audit.ts runs bun and prints the result.

export type Severity = "low" | "moderate" | "high" | "critical";

export interface Advisory {
  id: string;
  package: string;
  severity: Severity;
  title: string;
}

export interface AllowEntry {
  id: string;
  package: string;
  reason: string;
  expires: string;
}

const BLOCKING: ReadonlySet<string> = new Set(["high", "critical"]);
const DATE = /^\d{4}-\d{2}-\d{2}$/;
const GHSA_ID = /^GHSA(-[2-9cfghjmpqrvwx]{4}){3}$/;

type Raw = Record<string, unknown>;

function isRecord(value: unknown): value is Raw {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

/** Flattens the `bun audit --json` output (package name to advisory list) into the advisories at high or critical severity. */
export function parseAudit(json: string): Advisory[] {
  let parsed: unknown;
  try {
    parsed = JSON.parse(json);
  } catch {
    throw new Error("bun audit did not print JSON");
  }
  if (!isRecord(parsed)) throw new Error("bun audit printed JSON that is not a package map");
  const out: Advisory[] = [];
  for (const [pkg, list] of Object.entries(parsed)) {
    if (!Array.isArray(list)) throw new Error(`bun audit lists ${pkg} without an advisory array`);
    for (const item of list) {
      if (!isRecord(item) || typeof item.url !== "string" || typeof item.severity !== "string" || typeof item.title !== "string") {
        throw new Error(`bun audit lists a malformed advisory for ${pkg}`);
      }
      if (!BLOCKING.has(item.severity)) continue;
      const id = item.url.split("/").pop() ?? "";
      if (!GHSA_ID.test(id)) throw new Error(`bun audit lists an advisory for ${pkg} without a GHSA id: ${item.url}`);
      out.push({ id, package: pkg, severity: item.severity as Severity, title: item.title });
    }
  }
  return out;
}

/** Reads the allowlist file; every entry needs an advisory id, a package, a reason and a valid expiry date (YYYY-MM-DD). */
export function parseAllowlist(json: string): AllowEntry[] {
  let parsed: unknown;
  try {
    parsed = JSON.parse(json);
  } catch {
    throw new Error("the allowlist is not JSON");
  }
  if (!isRecord(parsed) || !Array.isArray(parsed.entries)) throw new Error('the allowlist needs an "entries" array');
  const seen = new Set<string>();
  return parsed.entries.map((raw, i): AllowEntry => {
    if (!isRecord(raw)) throw new Error(`allowlist entry ${i} is not an object`);
    const { id, package: pkg, reason, expires } = raw;
    if (typeof id !== "string" || !GHSA_ID.test(id)) throw new Error(`allowlist entry ${i} needs a GHSA advisory id`);
    if (typeof pkg !== "string" || pkg === "") throw new Error(`allowlist entry ${id} needs a package`);
    if (typeof reason !== "string" || reason.trim().length < 20) throw new Error(`allowlist entry ${id} needs a real reason`);
    if (typeof expires !== "string" || !DATE.test(expires) || Number.isNaN(Date.parse(`${expires}T00:00:00Z`))) {
      throw new Error(`allowlist entry ${id} needs an expiry date (YYYY-MM-DD)`);
    }
    const key = `${id}/${pkg}`;
    if (seen.has(key)) throw new Error(`allowlist entry ${id} for ${pkg} appears twice`);
    seen.add(key);
    return { id, package: pkg, reason, expires };
  });
}

/** Returns one message per problem; an empty list means the audit passes. `today` is YYYY-MM-DD (UTC). */
export function evaluate(advisories: readonly Advisory[], allowlist: readonly AllowEntry[], today: string): string[] {
  const problems: string[] = [];
  const key = (id: string, pkg: string) => `${id}/${pkg}`;
  const found = new Set(advisories.map((a) => key(a.id, a.package)));
  const allowed = new Map(allowlist.map((e) => [key(e.id, e.package), e]));

  for (const a of advisories) {
    const entry = allowed.get(key(a.id, a.package));
    if (!entry) problems.push(`${a.severity} advisory ${a.id} in ${a.package} is not allowlisted: ${a.title}`);
  }
  for (const e of allowlist) {
    if (!found.has(key(e.id, e.package))) {
      problems.push(`allowlist entry ${e.id} for ${e.package} matches no high or critical advisory any more: remove it`);
    } else if (e.expires < today) {
      problems.push(`allowlist entry ${e.id} for ${e.package} expired on ${e.expires}: upgrade the package or renew the entry after review`);
    }
  }
  return problems;
}
