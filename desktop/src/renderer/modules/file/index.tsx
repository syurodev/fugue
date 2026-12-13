import { FileText } from "lucide-react";
import type { FileAddon, SlotModule } from "../../slot";
import { FileSlot } from "./FileSlot";

/**
 * The File companion slot (FUG-261): read-only viewer for the files a session's transcript names, one tab each. Modules do not import each other, so
 * the registry hands in the addons other modules add to the editor (the Database module's `.sql` support).
 */
export function createFileModule(addons: readonly FileAddon[]): SlotModule {
  return {
    kind: "file",
    label: "File",
    titleNamesKind: true,
    icon: FileText,
    // biome-ignore lint/correctness/noComponentHookFactories: the module is made once at startup, so the component is stable; the registry hands in the addons because modules cannot import each other.
    Slot: (props) => <FileSlot {...props} addons={addons} />,
  };
}

/** The File slot with no addon. */
export const fileModule: SlotModule = createFileModule([]);
