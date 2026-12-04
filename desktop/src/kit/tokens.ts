export type ThemeMode = "light" | "dark";

export const THEME_MODES: readonly ThemeMode[] = ["light", "dark"] as const;

export type ControlSize = "xs" | "sm" | "md" | "lg";

export type StatusKind = "info" | "success" | "warning" | "danger";

export const STATUS_KINDS: readonly StatusKind[] = ["info", "success", "warning", "danger"] as const;

export type HueName = "red" | "orange" | "yellow" | "green" | "teal" | "blue" | "violet" | "pink";

export const PALETTE_HUES: readonly HueName[] = ["red", "orange", "yellow", "green", "teal", "blue", "violet", "pink"] as const;

export type EnvKind = "prod" | "stg" | "dev";

/** `--duration-smooth` (200ms) plus margin for `transitionend` fallback timers. */
export const SMOOTH_TRANSITION_FALLBACK_MS = 320;

/**
 * Applies the active theme mode to the root document element (`data-theme`).
 */
export function applyThemeMode(mode: ThemeMode, root: HTMLElement = document.documentElement): void {
  root.setAttribute("data-theme", mode);
  root.classList.toggle("dark", mode === "dark");
}
