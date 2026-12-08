// Classifies a bare link (one whose visible text is the address itself) into a short badge label. Pure: no React and
// no network. It only reads the address; whether the link may be opened is decided by the URL policy before this runs.

export type LinkBadgeKind = "pull-request" | "issue" | "commit" | "repository" | "linear" | "jira" | "link";

export interface LinkBadge {
  readonly kind: LinkBadgeKind;
  readonly label: string;
}

const GITHUB_HOSTS: ReadonlySet<string> = new Set(["github.com", "www.github.com"]);
const GITHUB_NAME = /^[A-Za-z0-9_.-]+$/;
const DIGITS = /^\d+$/;
const COMMIT_SHA = /^[0-9a-f]{7,40}$/i;
const TICKET_KEY = /^[A-Za-z][A-Za-z0-9]*-\d+$/;
const ATLASSIAN_SITE = /^[a-z0-9][a-z0-9-]*\.atlassian\.net$/;
const SEGMENT_LIMIT = 24;

const decode = (segment: string): string => {
  try {
    return decodeURIComponent(segment);
  } catch {
    return segment;
  }
};

const clip = (text: string): string => (text.length > SEGMENT_LIMIT ? `${text.slice(0, SEGMENT_LIMIT - 1)}…` : text);

function github(segments: readonly string[]): LinkBadge | undefined {
  const [owner, repo, section, id] = segments;
  if (!owner || !repo || !GITHUB_NAME.test(owner) || !GITHUB_NAME.test(repo)) return undefined;
  const slug = `${owner}/${repo}`;
  if (segments.length === 2) return { kind: "repository", label: slug };
  if (section === "pull" && id && DIGITS.test(id)) return { kind: "pull-request", label: `${slug}#${id}` };
  if (section === "issues" && id && DIGITS.test(id) && segments.length === 4) return { kind: "issue", label: `${slug}#${id}` };
  if (section === "commit" && id && COMMIT_SHA.test(id) && segments.length === 4) return { kind: "commit", label: `${slug}@${id.slice(0, 7).toLowerCase()}` };
  return undefined;
}

/** The short label of a link to a page that has no badge of its own: host, and the last path segment when there is one. */
function generic(url: URL, segments: readonly string[]): LinkBadge {
  const host = url.host.replace(/^www\./, "");
  const last = segments[segments.length - 1];
  if (!last) return { kind: "link", label: host };
  const tail = clip(decode(last));
  return { kind: "link", label: segments.length === 1 ? `${host}/${tail}` : `${host}/…/${tail}` };
}

/**
 * The badge for an http(s) address, or undefined when the address is not one (mailto, an unparsable string, one with
 * credentials). The host is compared exactly after parsing, so `github.com.evil.io` and `notgithub.com` are plain links.
 */
export function classifyLink(href: string): LinkBadge | undefined {
  let url: URL;
  try {
    url = new URL(href.trim());
  } catch {
    return undefined;
  }
  if (url.protocol !== "https:" && url.protocol !== "http:") return undefined;
  if (url.username || url.password || !url.hostname) return undefined;
  const segments = url.pathname
    .split("/")
    .filter(Boolean)
    .map((s) => s.trim());
  const host = url.hostname.toLowerCase();
  // A port or a lookalike host never earns a service badge: the badge would claim a destination the link does not have.
  const plain = url.port === "";

  if (plain && GITHUB_HOSTS.has(host)) {
    const badge = github(segments);
    if (badge) return badge;
  }
  if (plain && host === "linear.app" && segments[1] === "issue" && segments[2] && TICKET_KEY.test(segments[2])) {
    return { kind: "linear", label: segments[2].toUpperCase() };
  }
  if (plain && ATLASSIAN_SITE.test(host) && segments[0] === "browse" && segments[1] && TICKET_KEY.test(segments[1])) {
    return { kind: "jira", label: segments[1].toUpperCase() };
  }
  return generic(url, segments);
}

/**
 * True when a link's visible text is its own address: one string equal to the href, allowing for a trailing slash.
 * A link with any other text, or with formatting inside it, keeps what it shows.
 */
export function isBareLink(children: unknown, href: string): boolean {
  const text = Array.isArray(children) && children.length === 1 ? children[0] : children;
  if (typeof text !== "string") return false;
  const strip = (s: string) => s.trim().replace(/\/+$/, "");
  return strip(text) === strip(href);
}
