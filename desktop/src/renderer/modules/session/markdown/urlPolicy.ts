/** What a link or an image in a message may point to. Anything else is not a link and not an image. */
export const LINK_PREFIXES: readonly string[] = ["https://", "http://", "mailto:"];
export const IMAGE_PREFIXES: readonly string[] = ["https://"];

const startsWithAny = (url: string, prefixes: readonly string[]): boolean => {
  const lower = url.trim().toLowerCase();
  return prefixes.some((p) => lower.startsWith(p));
};

/** True for an address the system browser may be sent to: https, http or mailto. */
export const isAllowedLink = (href: unknown): href is string => typeof href === "string" && startsWithAny(href, LINK_PREFIXES);

/** True for an image address that may load: https only (no http, file, data or javascript). */
export const isAllowedImage = (src: unknown): src is string => typeof src === "string" && startsWithAny(src, IMAGE_PREFIXES);
