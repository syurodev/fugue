// The Import entry (FUG-351): a menu of the ways to bring requests in. Only the ones that work are listed; a source that does not
// exist yet is absent, not a disabled stub. The cURL source opens its panel in the slot, which S1f fills.

import { Terminal } from "lucide-react";
import type { ReactElement } from "react";
import { Menu, MenuItem } from "../../../kit";
import { apiViewStore } from "./viewStore";

export function ImportMenu({ trigger }: { readonly trigger: ReactElement }) {
  return (
    <Menu trigger={trigger} align="end">
      <MenuItem
        icon={<Terminal className="size-[var(--icon-sm)]" strokeWidth={1.5} aria-hidden />}
        onClick={() => apiViewStore.getState().select({ kind: "import", source: "curl" })}
      >
        cURL command
      </MenuItem>
    </Menu>
  );
}
