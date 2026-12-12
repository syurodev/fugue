import { FileText } from "lucide-react";
import type { SlotModule } from "../../slot";
import { FileSlot } from "./FileSlot";

/** The File companion slot (FUG-261): read-only viewer for the files a session's transcript names, one tab each. */
export const fileModule: SlotModule = {
  kind: "file",
  label: "File",
  titleNamesKind: true,
  icon: FileText,
  Slot: FileSlot,
};
