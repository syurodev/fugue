import { type ClassValue, clsx } from "clsx";
import { extendTailwindMerge } from "tailwind-merge";

// The class joiner the shadcn recipes expect: later classes win over earlier ones that set the same thing
// (`px-md` over `p-0`, `rounded-full` over `rounded-sm`). The kit's own `cn` only joins, so recipe files import this one.
// The type scale of kit/tokens.css is declared so that `text-small` is read as a size and not as a colour.
const merge = extendTailwindMerge({
  extend: {
    classGroups: {
      "font-size": [{ text: ["caption", "small", "body", "label", "prose", "title", "heading", "display", "code", "code-small"] }],
    },
  },
});

export function cn(...inputs: ClassValue[]): string {
  return merge(clsx(inputs));
}
