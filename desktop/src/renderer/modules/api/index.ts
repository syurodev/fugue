import { Globe } from "lucide-react";
import type { SlotModule } from "../../slot";
import { ApiSidebar } from "./ApiSidebar";
import { ApiSlot } from "./ApiSlot";

/**
 * The API client section: the collection tree and the environment bar in the sidebar, the request workbench and the environment editor
 * in the slot (fugue.apiclient.v1, api-client.mdx §10).
 */
export const apiModule: SlotModule = {
  kind: "api",
  label: "API client",
  titleNamesKind: true,
  icon: Globe,
  Slot: ApiSlot,
  Sidebar: ApiSidebar,
};
