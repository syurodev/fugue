// Pure URL/src classification and SSRF-safe public-host check for message images (ES-04, H-60 §10.1).
// Shared by the main process session filter and the renderer markdown image component.

export type ImageSrcKind = "remote" | "local" | "blocked";

const SCHEME_RE = /^([a-zA-Z][a-zA-Z0-9+.-]*):/;
const IPV4_RE = /^(\d{1,3})\.(\d{1,3})\.(\d{1,3})\.(\d{1,3})$/;

function hasControlChar(value: string): boolean {
  for (let i = 0; i < value.length; i++) {
    const code = value.charCodeAt(i);
    if (code < 0x20 || code === 0x7f) return true;
  }
  return false;
}

/**
 * Classifies a markdown image `src` into remote (valid https URL), local (relative/absolute
 * path, `~/...`, or `file:` for FUG-156), or blocked (http:, data:, javascript:, etc.).
 */
export function classifyImageSrc(raw: string): ImageSrcKind {
  const trimmed = raw.trim();
  if (!trimmed || hasControlChar(trimmed) || trimmed.startsWith("//")) return "blocked";

  const schemeMatch = SCHEME_RE.exec(trimmed);
  if (schemeMatch) {
    const scheme = (schemeMatch[1] ?? "").toLowerCase();
    if (scheme === "https") {
      try {
        return new URL(trimmed).protocol === "https:" ? "remote" : "blocked";
      } catch {
        return "blocked";
      }
    }
    if (scheme === "file") return "local";
    return "blocked";
  }

  return "local";
}

function isBlockedIpv4(a: number, b: number, c: number, d: number): boolean {
  if (a === 0 || a === 10 || a === 127) return true; // 0.0.0.0/8, 10.0.0.0/8, 127.0.0.0/8
  if (a === 100 && b >= 64 && b <= 127) return true; // 100.64.0.0/10 (CGNAT)
  if (a === 169 && b === 254) return true; // 169.254.0.0/16 (link-local)
  if (a === 172 && b >= 16 && b <= 31) return true; // 172.16.0.0/12 (private)
  if (a === 192 && b === 168) return true; // 192.168.0.0/16 (private)
  if (a >= 224 && a <= 239) return true; // 224.0.0.0/4 (multicast)
  if (a === 255 && b === 255 && c === 255 && d === 255) return true; // 255.255.255.255 (broadcast)
  return false;
}

// WHATWG URL already validates IPv6 literals, lowercases hex, and normalizes embedded IPv4
// into two hex groups (e.g. [::ffff:127.0.0.1] -> [::ffff:7f00:1]), so expanding `::` yields 8 hextets.
function parseIpv6Groups(hostname: string): number[] | null {
  if (!hostname.startsWith("[") || !hostname.endsWith("]")) return null;
  const inner = hostname.slice(1, -1);
  const halves = inner.split("::");
  if (halves.length > 2) return null;
  const left = halves[0] ? halves[0].split(":") : [];
  const right = halves.length === 2 && halves[1] ? halves[1].split(":") : [];
  const missing = 8 - (left.length + right.length);
  if (halves.length === 1 ? missing !== 0 : missing < 1) return null;
  const groups = [...left, ...Array<string>(missing).fill("0"), ...right].map((hex) => Number.parseInt(hex, 16));
  return groups.length === 8 && groups.every((g) => Number.isInteger(g) && g >= 0 && g <= 0xffff) ? groups : null;
}

function isBlockedEmbeddedIpv4(hi: number, lo: number): boolean {
  return isBlockedIpv4(hi >>> 8, hi & 0xff, lo >>> 8, lo & 0xff);
}

function isBlockedIpv6(hostname: string): boolean {
  const groups = parseIpv6Groups(hostname);
  if (!groups) return true; // Fail closed on any unexpected bracketed literal.
  const [g0 = 0, g1 = 0, g2 = 0, g3 = 0, g4 = 0, g5 = 0, g6 = 0, g7 = 0] = groups;

  if (g0 === 0 && g1 === 0 && g2 === 0 && g3 === 0 && g4 === 0 && g5 === 0 && g6 === 0 && (g7 === 0 || g7 === 1)) return true; // :: and ::1
  if ((g0 & 0xfe00) === 0xfc00) return true; // fc00::/7 (unique local)
  if ((g0 & 0xffc0) === 0xfe80) return true; // fe80::/10 (link-local)
  if ((g0 & 0xff00) === 0xff00) return true; // ff00::/8 (multicast)

  // Embedded-IPv4 transition prefixes can tunnel requests to private IPv4 hosts:
  // - ::ffff:0:0/96 (IPv4-mapped) and ::/96 (deprecated IPv4-compatible, excluding :: and ::1 above) carry IPv4 in g6..g7.
  // - 64:ff9b::/96 (NAT64 well-known prefix) maps g6..g7 to the translated IPv4 target.
  // - 2002::/16 (6to4) embeds the IPv4 relay/target address in g1..g2.
  if (g0 === 0 && g1 === 0 && g2 === 0 && g3 === 0 && g4 === 0 && (g5 === 0xffff || g5 === 0)) {
    return isBlockedEmbeddedIpv4(g6, g7);
  }
  if (g0 === 0x0064 && g1 === 0xff9b && g2 === 0 && g3 === 0 && g4 === 0 && g5 === 0) {
    return isBlockedEmbeddedIpv4(g6, g7);
  }
  if (g0 === 0x2002) {
    return isBlockedEmbeddedIpv4(g1, g2);
  }
  return false;
}

function isBlockedHostname(normalizedHostname: string): boolean {
  const host = normalizedHostname.toLowerCase().replace(/\.+$/, "");
  if (!host) return true;

  if (host.startsWith("[")) return isBlockedIpv6(host);

  // WHATWG URL converts all IPv4 forms (decimal, hex, octal, shorthand) to dotted-decimal a.b.c.d.
  const ipv4 = IPV4_RE.exec(host);
  if (ipv4) {
    const octets = [Number(ipv4[1]), Number(ipv4[2]), Number(ipv4[3]), Number(ipv4[4])] as const;
    if (octets.every((o) => o <= 255)) return isBlockedIpv4(octets[0], octets[1], octets[2], octets[3]);
  }

  if (!host.includes(".")) return true; // Single-label name (e.g. localhost, router).
  if (host === "localhost" || host.endsWith(".localhost")) return true;
  if (host.endsWith(".local") || host.endsWith(".internal") || host === "home.arpa" || host.endsWith(".home.arpa")) return true;
  return false;
}

/**
 * Returns true only when `raw` parses as an `https:` URL with no embedded credentials
 * and a public hostname (not loopback, private, link-local, CGNAT, multicast, or internal DNS).
 */
export function isPublicImageUrl(raw: string): boolean {
  let url: URL;
  try {
    url = new URL(raw);
  } catch {
    return false;
  }
  if (url.protocol !== "https:") return false;
  if (url.username !== "" || url.password !== "") return false;
  return !isBlockedHostname(url.hostname);
}
