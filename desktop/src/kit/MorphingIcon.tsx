import { type IconNode, MorphIcon, type MorphIconProps, type SpringPreset } from "morphicons/react";

/** Lucide 24×24 IconNode definitions for state-changing controls. */
export const MORPH_ICONS = {
  send: [
    [
      "path",
      {
        d: "M14.536 21.686a.5.5 0 0 0 .937-.024l6.5-19a.496.496 0 0 0-.635-.635l-19 6.5a.5.5 0 0 0-.024.937l7.93 3.18a2 2 0 0 1 1.112 1.11z",
      },
    ],
    ["path", { d: "m21.854 2.147-10.94 10.939" }],
  ],
  stop: [["rect", { width: "18", height: "18", x: "3", y: "3", rx: "2" }]],
  copy: [
    ["rect", { width: "14", height: "14", x: "8", y: "8", rx: "2", ry: "2" }],
    ["path", { d: "M4 16c-1.1 0-2-.9-2-2V4c0-1.1.9-2 2-2h10c1.1 0 2 .9 2 2" }],
  ],
  check: [["path", { d: "M20 6 9 17l-5-5" }]],
  x: [
    ["path", { d: "M18 6 6 18" }],
    ["path", { d: "m6 6 12 12" }],
  ],
  maximize2: [
    ["path", { d: "M15 3h6v6" }],
    ["path", { d: "m21 3-7 7" }],
    ["path", { d: "m3 21 7-7" }],
    ["path", { d: "M9 21H3v-6" }],
  ],
  minimize2: [
    ["path", { d: "m14 10 7-7" }],
    ["path", { d: "M20 10h-6V4" }],
    ["path", { d: "m3 21 7-7" }],
    ["path", { d: "M4 14h6v6" }],
  ],
} as const satisfies Record<string, IconNode>;

export interface MorphingIconProps extends Omit<MorphIconProps, "icon" | "reducedMotion"> {
  readonly icon: IconNode;
  readonly spring?: SpringPreset;
}

/**
 * Spring-animated SVG icon morphing wrapper backed by `morphicons/react`.
 * Honors `prefers-reduced-motion: reduce` automatically via `reducedMotion="user"`.
 */
export function MorphingIcon({ icon, strokeWidth = 1.5, spring = "snappy", ...props }: MorphingIconProps) {
  return <MorphIcon icon={icon} strokeWidth={strokeWidth} spring={spring} reducedMotion="user" aria-hidden {...props} />;
}
