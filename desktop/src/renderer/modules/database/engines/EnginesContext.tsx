import { createContext, type ReactNode, useContext } from "react";
import { ENGINES } from "./registry";
import type { DbEngineRegistry } from "./types";

const EnginesContext = createContext<DbEngineRegistry>(ENGINES);

/** The engines the Database screens render from. The app uses the shipped registry; a test can give another. */
export function EnginesProvider({ engines, children }: { readonly engines: DbEngineRegistry; readonly children?: ReactNode }) {
  return <EnginesContext.Provider value={engines}>{children}</EnginesContext.Provider>;
}

export const useEngines = (): DbEngineRegistry => useContext(EnginesContext);
