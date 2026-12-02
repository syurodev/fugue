import { createContext, type ReactNode, useContext } from "react";
import type { SlotChrome } from "../../kit";

const SlotChromeContext = createContext<SlotChrome | null>(null);

export function SlotChromeProvider({ chrome, children }: { readonly chrome: SlotChrome; readonly children?: ReactNode }) {
  return <SlotChromeContext.Provider value={chrome}>{children}</SlotChromeContext.Provider>;
}

/** The frame-owned chrome of the slot this component renders in. Pass it to `SlotContainer` unchanged. */
export function useSlotChrome(): SlotChrome {
  const chrome = useContext(SlotChromeContext);
  if (!chrome) throw new Error("useSlotChrome must be used inside a slot rendered by the frame");
  return chrome;
}
