import { type ClassValue, clsx } from "clsx";
import { extendTailwindMerge } from "tailwind-merge";

// Kit tokens in kit/tokens.css are registered so tailwind-merge distinguishes kit typography
// (`text-small`, `text-prose`, `text-code-small`, ...) from color tokens (`text-fg`, ...),
// resolves semantic spacing (`px-md`, `gap-lg`), radii (`rounded-island`), elevation (`shadow-float`),
// and floating z-layers (`z-sticky`, `z-popup`, ...).
const merge = extendTailwindMerge({
  extend: {
    theme: {
      text: ["caption", "small", "body", "label", "prose", "title", "heading", "display", "code", "code-small"],
      spacing: ["xxs", "xs", "sm", "md", "lg", "xl", "xxl", "xxxl"],
      radius: ["island"],
      shadow: ["float"],
    },
    classGroups: {
      z: [{ z: ["sticky", "backdrop", "popup", "toast", "tooltip"] }],
    },
  },
});

export type { ClassValue };

/**
 * Joins and merges Tailwind classes using kit tokens so later overrides win over earlier defaults.
 */
export function cn(...inputs: ClassValue[]): string {
  return merge(clsx(inputs));
}
