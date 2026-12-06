import type { SlotKind, SlotModule } from "../slot";
import { accountsModule } from "./accounts";
import { emptyModule } from "./empty";
import { inboxModule } from "./inbox";
import { sessionModule } from "./session";
import { settingsModule } from "./settings";
import { tasksModule } from "./tasks";
import { vaultModule } from "./vault";
import { workitemsModule } from "./workitems";

/** The only place the frame sees modules. */
export const SLOT_MODULES: Readonly<Record<SlotKind, SlotModule>> = {
  session: sessionModule,
  inbox: inboxModule,
  tasks: tasksModule,
  workitems: workitemsModule,
  accounts: accountsModule,
  vault: vaultModule,
  settings: settingsModule,
  empty: emptyModule,
};
