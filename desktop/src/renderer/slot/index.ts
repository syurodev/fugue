export { type SlotActions, SlotActionsProvider, useSlotActions } from "./actions";
export { SlotChromeProvider, useSlotChrome } from "./chrome";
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
export type { DraftSeed, NewPaneInput, SlotIconProps, SlotKind, SlotModule, SlotPane, SlotProps } from "./types";
