import { Settings } from "lucide-react";
import { useState } from "react";
import { PanelCard, Select, SlotContainer, Switch } from "../../../kit";
import { type SlotProps, useSlotChrome } from "../../slot";

function SettingsBody() {
  const [autoConnect, setAutoConnect] = useState(true);
  const [density, setDensity] = useState<string | null>("islands");
  return (
    <div className="flex flex-col gap-5">
      <PanelCard
        title={
          <span className="flex items-center gap-2">
            <Settings className="size-[var(--icon-sm)] text-icon-muted" strokeWidth={1.5} aria-hidden />
            <span>Desktop shell preferences</span>
          </span>
        }
      >
        <div className="flex flex-col gap-1">
          <Switch checked={autoConnect} onCheckedChange={setAutoConnect} label="Auto-start local host daemon" />
          <p className="m-0 text-small text-fg-muted">Spawn and verify fugue-hostd automatically when the first window opens.</p>
        </div>
        <Select
          label="Window surface style"
          value={density}
          onValueChange={setDensity}
          options={[
            { value: "islands", label: "Islands (4px gutters, 12px radius)" },
            { value: "compact", label: "Compact Islands" },
          ]}
        />
      </PanelCard>
    </div>
  );
}

export function SettingsSlot(_props: SlotProps) {
  const chrome = useSlotChrome();
  return (
    <SlotContainer chrome={chrome} layout="centered">
      <SettingsBody />
    </SlotContainer>
  );
}
