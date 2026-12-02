import { classifyImageSrc, type ImageSrcKind, isPublicImageUrl } from "../../../data";

export { classifyImageSrc, type ImageSrcKind, isPublicImageUrl };

/** What a link in a message may point to. Anything else is not a link. */
export const LINK_PREFIXES: readonly string[] = ["https://", "http://", "mailto:"];

const startsWithAny = (url: string, prefixes: readonly string[]): boolean => {
  const lower = url.trim().toLowerCase();
  return prefixes.some((p) => lower.startsWith(p));
};

/** True for an address the system browser may be sent to: https, http or mailto. */
export const isAllowedLink = (href: unknown): href is string => typeof href === "string" && startsWithAny(href, LINK_PREFIXES);

/** True for a remote image address that may load: public https only (no private network, http, local, data or javascript). */
export const isAllowedImage = (src: unknown): src is string => typeof src === "string" && classifyImageSrc(src) === "remote" && isPublicImageUrl(src);
