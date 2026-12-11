import type { SlotKind, SlotModule } from "../slot";
import { accountsModule } from "./accounts";
import { emptyModule } from "./empty";
import { fileModule } from "./file";
import { inboxModule } from "./inbox";
import { memoryModule } from "./memory";
import { sessionModule, subagentsModule } from "./session";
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
  memory: memoryModule,
  subagents: subagentsModule,
  file: fileModule,
  empty: emptyModule,
};
