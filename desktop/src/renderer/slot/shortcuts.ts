import { createContext, useContext, useEffect, useEffectEvent } from "react";

/** Keys the frame owns. A module cannot register them; the frame handles them before any slot shortcut. */
export const RESERVED_GLOBAL_KEYS: readonly string[] = ["mod+b", "mod+p", "mod+shift+n", "mod+shift+enter", "mod+1", "mod+2", "mod+3", "mod+4"];

export function isReservedGlobalKey(keys: string): boolean {
  return RESERVED_GLOBAL_KEYS.includes(keys.toLowerCase());
}

export interface SlotShortcutOptions {
  /** Also fire while focus is in a text input. Off by default. */
  readonly inTextInput?: boolean;
}

interface Registered {
  readonly keys: string;
  readonly handler: (event: KeyboardEvent) => void;
  readonly options: SlotShortcutOptions;
}

export interface DispatchContext {
  readonly activeSlotId: string;
  readonly overlayOpen: boolean;
}

export interface SlotShortcutRegistry {
  register(slotId: string, shortcut: Registered): () => void;
  /** Runs the first matching shortcut of the active slot. Returns true when one ran. */
  dispatch(event: KeyboardEvent, context: DispatchContext): boolean;
}

/** "mod+shift+k": mod is Ctrl or Cmd, "ctrl" is the Control key alone (Cmd must be up); modifiers not named must be up. */
export function matchesKeys(event: KeyboardEvent, keys: string): boolean {
  const parts = keys.toLowerCase().split("+");
  const key = parts[parts.length - 1];
  const mods = new Set(parts.slice(0, -1));
  if (mods.has("ctrl")) {
    if (!event.ctrlKey || event.metaKey) return false;
  } else if (mods.has("mod") !== (event.metaKey || event.ctrlKey)) return false;
  if (mods.has("shift") !== event.shiftKey) return false;
  if (mods.has("alt") !== event.altKey) return false;
  return event.key.toLowerCase() === key;
}

export function isTextInputTarget(target: EventTarget | null): boolean {
  const el = target as { tagName?: string; isContentEditable?: boolean } | null;
  if (!el?.tagName) return false;
  const tag = el.tagName.toLowerCase();
  return tag === "input" || tag === "textarea" || tag === "select" || el.isContentEditable === true;
}

export function createSlotShortcutRegistry(): SlotShortcutRegistry {
  const bySlot = new Map<string, Set<Registered>>();
  return {
    register(slotId, shortcut) {
      if (isReservedGlobalKey(shortcut.keys)) throw new Error(`"${shortcut.keys}" is a reserved global key owned by the frame`);
      let set = bySlot.get(slotId);
      if (!set) {
        set = new Set();
        bySlot.set(slotId, set);
      }
      set.add(shortcut);
      return () => {
        set.delete(shortcut);
      };
    },
    dispatch(event, context) {
      if (event.isComposing || context.overlayOpen) return false;
      const inInput = isTextInputTarget(event.target);
      for (const shortcut of bySlot.get(context.activeSlotId) ?? []) {
        if (inInput && !shortcut.options.inTextInput) continue;
        if (!matchesKeys(event, shortcut.keys)) continue;
        shortcut.handler(event);
        return true;
      }
      return false;
    },
  };
}

export interface SlotShortcutScopeValue {
  readonly registry: SlotShortcutRegistry;
  readonly slotId: string;
}

export const SlotShortcutScope = createContext<SlotShortcutScopeValue | null>(null);

/**
 * Registers a shortcut for this slot. The frame's single keydown listener runs it only when the
 * slot is active, no overlay is open, focus is not in a text input (unless `options.inTextInput`)
 * and the event is not part of an IME composition.
 */
export function useSlotShortcut(keys: string, handler: (event: KeyboardEvent) => void, options: SlotShortcutOptions = {}): void {
  const scope = useContext(SlotShortcutScope);
  const onKey = useEffectEvent((event: KeyboardEvent) => handler(event));
  const inTextInput = options.inTextInput ?? false;
  useEffect(() => {
    if (!scope) return;
    return scope.registry.register(scope.slotId, { keys, handler: onKey, options: { inTextInput } });
  }, [scope, keys, inTextInput]);
}
