import type { ThemeMode } from "../../kit";
import type { WindowPlatform } from "../../shared/windowControls";
import { AppFrame } from "./AppFrame";
import { SAMPLE_INITIAL_PANES, SAMPLE_SESSIONS, SAMPLE_WORKSPACES } from "./sampleData";
import type { SlotPreset } from "./types";

function parseThemeParam(): ThemeMode {
  const param = new URLSearchParams(window.location.search).get("theme");
  if (param === "dark" || param === "light") return param;
  return window.matchMedia?.("(prefers-color-scheme: dark)").matches ? "dark" : "light";
}

function parsePlatformParam(): WindowPlatform | undefined {
  const param = new URLSearchParams(window.location.search).get("platform");
  if (param === "darwin" || param === "linux" || param === "win32" || param === "other") return param;
  return undefined;
}

function parsePresetParam(): Exclude<SlotPreset, "custom"> {
  const param = new URLSearchParams(window.location.search).get("preset");
  if (param === "1-up" || param === "2-up" || param === "2x2") return param;
  return "2-up";
}

export function AppFramePreview() {
  return (
    <AppFrame
      initialTheme={parseThemeParam()}
      platformOverride={parsePlatformParam()}
      initialPreset={parsePresetParam()}
      initialWorkspaces={SAMPLE_WORKSPACES}
      initialSessions={SAMPLE_SESSIONS}
      initialPanes={SAMPLE_INITIAL_PANES}
      connectionLabel="Connected · v0.14.0"
      connectionStatus="success"
    />
  );
}
