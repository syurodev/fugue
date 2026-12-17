// The Settings tab (FUG-352): timeout, redirects and the TLS check. Turning the check off is allowed and loud: the editor keeps a red
// banner up (see TlsBanner) for as long as it is off, with no "don't ask again".

import { Switch, TextField } from "../../../../kit";
import { DEFAULT_TIMEOUT_SECONDS } from "../../../data";

export interface SettingsTabProps {
  readonly timeoutSeconds: number;
  readonly followRedirects: boolean;
  readonly verifyTls: boolean;
  readonly onChange: (patch: { timeoutSeconds?: number; followRedirects?: boolean; verifyTls?: boolean }) => void;
}

export function SettingsTab({ timeoutSeconds, followRedirects, verifyTls, onChange }: SettingsTabProps) {
  return (
    <div data-part="api-settings" className="flex max-w-[480px] flex-col gap-lg">
      <TextField
        label="Timeout"
        variant="number"
        unit="s"
        min={0}
        max={3600}
        value={timeoutSeconds === 0 ? "" : String(timeoutSeconds)}
        placeholder={String(DEFAULT_TIMEOUT_SECONDS)}
        helper={`Empty uses the host's default of ${DEFAULT_TIMEOUT_SECONDS} seconds.`}
        onValueChange={(text) => {
          const seconds = Number.parseInt(text, 10);
          onChange({ timeoutSeconds: Number.isFinite(seconds) && seconds > 0 ? seconds : 0 });
        }}
      />
      <Switch label="Follow redirects" checked={followRedirects} onCheckedChange={(on) => onChange({ followRedirects: on })} />
      <Switch label="Verify the TLS certificate" checked={verifyTls} onCheckedChange={(on) => onChange({ verifyTls: on })} />
    </div>
  );
}
