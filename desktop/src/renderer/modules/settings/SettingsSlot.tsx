import { SlotContainer } from "../../../kit";
import { type SlotProps, useSlotChrome } from "../../slot";
import { PreferencesCard } from "./PreferencesCard";
import { WorkspaceConfig } from "./WorkspaceConfig";

export function SettingsSlot({ pane }: SlotProps) {
  const chrome = useSlotChrome();
  return (
    <SlotContainer chrome={chrome} layout="centered">
      <div className="flex flex-col gap-5" data-part="settings-slot">
        <PreferencesCard />
        <WorkspaceConfig initialWorkspaceId={pane.workspaceId} />
      </div>
    </SlotContainer>
  );
}
