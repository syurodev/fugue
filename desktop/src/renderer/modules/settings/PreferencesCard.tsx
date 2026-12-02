// Desktop preferences, backed by fugue.appstate.v1 (FUG-148). Today that is the
// theme mode; the document also carries a UI scale the Gio app wrote, which
// this card keeps as it is when it saves.

import { Palette } from "lucide-react";
import { useRef, useState } from "react";
import { Banner, PanelCard, Select, Spinner } from "../../../kit";
import { classifyWorkspaceError, normalizeThemeMode, type PreferencesVM, THEME_MODES, type ThemeModePref, useHostData, usePreferences } from "../../data";

const THEME_OPTIONS = THEME_MODES.map((value) => ({ value, label: value === "system" ? "System" : value === "light" ? "Light" : "Dark" }));

export function PreferencesCard() {
  const prefs = usePreferences();
  const data = useHostData();
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const inFlight = useRef(false);

  const save = async (current: PreferencesVM, themeMode: ThemeModePref) => {
    if (inFlight.current || themeMode === current.themeMode) return;
    inFlight.current = true;
    setSaving(true);
    setError(null);
    try {
      await data.preferences.put({ themeMode, uiScale: current.uiScale }, current.revision);
    } catch (failure) {
      const classified = classifyWorkspaceError(failure);
      setError(classified.kind === "config_changed" ? "The preferences changed somewhere else. The current ones are shown; choose again." : classified.message);
      await prefs.refetch();
    } finally {
      inFlight.current = false;
      setSaving(false);
    }
  };

  return (
    <PanelCard
      title={
        <span className="flex items-center gap-md">
          <Palette className="size-[var(--icon-sm)] text-icon-muted" strokeWidth={1.5} aria-hidden />
          Desktop preferences
        </span>
      }
    >
      {prefs.isLoading ? (
        <Spinner />
      ) : prefs.error || !prefs.data ? (
        <Banner kind="danger" message="Could not read the desktop preferences." actionLabel="Retry" onAction={() => void prefs.refetch()} />
      ) : (
        <div className="flex flex-col gap-md" data-part="preferences">
          {prefs.data.higherSchema ? (
            <Banner kind="warning" message="These preferences were saved by a newer version of Fugue. They are shown as defaults and left unchanged." />
          ) : null}
          <Select
            label="Theme"
            helper="System follows the appearance of your operating system and changes with it."
            value={prefs.data.themeMode}
            disabled={saving || prefs.data.higherSchema}
            options={THEME_OPTIONS}
            onValueChange={(next) => prefs.data && void save(prefs.data, normalizeThemeMode(next))}
          />
          {error ? (
            <p role="alert" className="m-0 text-small text-status-danger">
              {error}
            </p>
          ) : null}
        </div>
      )}
    </PanelCard>
  );
}
