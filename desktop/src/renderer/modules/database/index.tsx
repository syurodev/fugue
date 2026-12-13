import { Database } from "lucide-react";
import type { ComponentType } from "react";
import type { SlotModule } from "../../slot";
import { DatabaseSidebar } from "./DatabaseSidebar";
import { DatabaseSlot } from "./DatabaseSlot";
import type { SshPickerProps } from "./SshSslTab";

export type { SshPickerProps } from "./SshSslTab";
export { sqlFileAddon } from "./sqlfile";

/**
 * The Database section: a connection tree in the sidebar and the connection form in the slot (fugue.database.v1, database.mdx §5 and
 * §8). Modules do not import each other, so the registry hands in the SSH module's configuration picker.
 */
export function createDatabaseModule(SshPicker: ComponentType<SshPickerProps>): SlotModule {
  return {
    kind: "database",
    label: "Database",
    titleNamesKind: true,
    icon: Database,
    Slot: (props) => <DatabaseSlot {...props} SshPicker={SshPicker} />,
    Sidebar: DatabaseSidebar,
  };
}
