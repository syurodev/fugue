// The names the editor completes (FUG-293), from the host's `CompletionSnapshot`: schemas, their tables and views, and the columns of each. The
// editor takes them as a namespace; a name stays exactly as the catalog has it (the dialect quotes it when it must).

import type { SqlSchemaNames } from "../../../../kit";
import type { CompletionVM } from "../../../data";

/** `{ public: { orders: ["id", "total"] } }`: schema, then table, then column names. */
export function completionNamespace(snapshot: CompletionVM): SqlSchemaNames {
  const out: Record<string, Record<string, readonly string[]>> = {};
  for (const schema of snapshot.schemas) {
    if (schema.name === "") continue;
    const tables: Record<string, readonly string[]> = {};
    for (const table of schema.tables) {
      if (table.name !== "") tables[table.name] = table.columns.map((c) => c.name).filter((n) => n !== "");
    }
    out[schema.name] = tables;
  }
  return out;
}
