export { type SlotActions, SlotActionsProvider, useOptionalSlotActions, useSlotActions } from "./actions";
export { SlotChromeProvider, useSlotChrome } from "./chrome";
export { closeFileTab, MAX_FILE_TABS, mergeFileTabs } from "./fileTabs";
export {
  createSlotShortcutRegistry,
  type DispatchContext,
  isReservedGlobalKey,
  matchesKeys,
  RESERVED_GLOBAL_KEYS,
  type SlotShortcutOptions,
  type SlotShortcutRegistry,
  SlotShortcutScope,
  useSlotShortcut,
} from "./shortcuts";
export type { DraftSeed, FileTab, NewPaneInput, SlotIconProps, SlotKind, SlotModule, SlotPane, SlotProps } from "./types";
export { allUnsaved, notifyUnsaved, registerUnsaved, slotHasUnsaved, subscribeUnsaved, type UnsavedSource, unsavedOfSlot, unsavedTotal } from "./unsaved";
