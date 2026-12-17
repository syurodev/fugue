// The two sentences of the host that name what the client cannot always work out itself (api-client.mdx §15, AC-21): which secrets an
// unapproved send would open and who would receive them, and the variable a send names as undefined. The host builds them after it has
// applied the folders above the request, so they are what the dialog trusts over its own reading. Neither ever carries a secret value.

export interface BindingMessage {
  readonly environment: string;
  readonly secrets: readonly { readonly variable: string; readonly secretRef: string; readonly secretScope: "global" | "workspace" }[];
  /** Empty when the host says "unknown host". */
  readonly hosts: readonly string[];
}

const BINDING = /^secret binding approval required for root "[^"]*" environment "([^"]*)": (.+) would be sent to (.+)$/s;
const BOUND = /(\S+) \(ref=(.*?), scope=(global|workspace)\)/g;

export function parseBindingMessage(detail: string): BindingMessage | null {
  const found = BINDING.exec(detail.trim());
  if (!found) return null;
  const secrets = [...(found[2] ?? "").matchAll(BOUND)].map((m) => ({
    variable: m[1] ?? "",
    secretRef: m[2] ?? "",
    secretScope: m[3] === "workspace" ? ("workspace" as const) : ("global" as const),
  }));
  if (secrets.length === 0) return null;
  const hosts = (found[3] ?? "")
    .split(", ")
    .map((h) => h.trim())
    .filter((h) => h !== "" && h !== "unknown host");
  return { environment: found[1] ?? "", secrets, hosts };
}

const UNDEFINED = /variable "([^"]+)" is not defined/;

/** The variable the host names as undefined, or "". */
export function undefinedNamedBy(detail: string): string {
  return UNDEFINED.exec(detail)?.[1] ?? "";
}
