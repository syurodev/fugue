import type { FileAddon } from "../../../slot";
import { SqlFrame } from "./SqlFrame";
import { sqlRunners } from "./sqlRunners";

/**
 * The Database module's addon for the File slot (FUG-293): a `.sql` file gets a connection bar, Run, a results panel, completion from the
 * connection's catalog and a history panel, in the one editor of the File slot. Modules do not import each other, so the registry hands this to
 * the File module.
 */
export const sqlFileAddon: FileAddon = {
  id: "sql",
  matches: (fileName) => /\.sql$/i.test(fileName),
  Frame: SqlFrame,
  release: (slotId, path) => sqlRunners.release(slotId, path),
  holds: (slotId, path) => sqlRunners.holds(slotId, path),
  endHeld: (slotId, path) => sqlRunners.endHeld(slotId, path),
};
