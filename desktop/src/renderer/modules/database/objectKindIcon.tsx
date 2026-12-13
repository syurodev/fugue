// The icon of a database object, shared by the tree rows and the workbench tabs so a table looks the same in both.

import { Cog, Eye, Layers, ListOrdered, SquareFunction, Table2 } from "lucide-react";
import type { DbObjectKindVM } from "../../data";

export const KIND_ICON: Readonly<Record<DbObjectKindVM, typeof Table2>> = {
  table: Table2,
  view: Eye,
  materialized_view: Layers,
  sequence: ListOrdered,
  function: SquareFunction,
  procedure: Cog,
};

/** The kinds a workbench tab can show: the ones with rows to read. */
export type TableTabKind = Extract<DbObjectKindVM, "table" | "view" | "materialized_view">;

export function TableIcon({ kind }: { readonly kind: DbObjectKindVM }) {
  const Icon = KIND_ICON[kind];
  return <Icon className="size-[var(--icon-xs)] shrink-0 text-icon-muted" strokeWidth={1.5} aria-hidden />;
}
