import type { SlotKind, SlotModule } from "../slot";
import { accountsModule } from "./accounts";
import { apiModule } from "./api";
import { createDatabaseModule, sqlFileAddon } from "./database";
import { emptyModule } from "./empty";
import { createFileModule } from "./file";
import { FilesSidebar, QuickOpen } from "./files";
import { inboxModule } from "./inbox";
import { memoryModule } from "./memory";
import { sessionModule, subagentsModule } from "./session";
import { settingsModule } from "./settings";
import { SshConfigPicker, sshModule } from "./ssh";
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
  ssh: sshModule,
  database: createDatabaseModule(SshConfigPicker),
  api: apiModule,
  settings: settingsModule,
  memory: memoryModule,
  subagents: subagentsModule,
  // Modules do not import each other: the File module is given the Database module's `.sql` support here (FUG-293).
  file: createFileModule([sqlFileAddon]),
  empty: emptyModule,
};

/** The Files rail (FUG-267): a sidebar and the Quick open palette. It has no slot kind: files open in the File slot. */
export const FILES_RAIL = { Sidebar: FilesSidebar, QuickOpen } as const;
export type { FilesSelection, OpenFileRequest } from "./files";
