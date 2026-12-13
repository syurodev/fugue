import { describe, expect, it } from "vitest";
import { completionNamespace } from "./completionNames";

describe("the names the editor completes", () => {
  it("nests schema, table and column names as the catalog has them", () => {
    const names = completionNamespace({
      truncated: false,
      schemas: [
        {
          name: "public",
          tables: [
            {
              name: "orders",
              kind: "table",
              columns: [
                { name: "id", type: "int4" },
                { name: "Total Due", type: "numeric" },
              ],
            },
          ],
        },
        { name: "audit", tables: [] },
      ],
    });
    expect(names).toEqual({ public: { orders: ["id", "Total Due"] }, audit: {} });
  });

  it("drops a nameless schema, table or column", () => {
    const names = completionNamespace({
      truncated: false,
      schemas: [
        { name: "", tables: [] },
        {
          name: "s",
          tables: [
            { name: "", kind: "table", columns: [] },
            { name: "t", kind: "view", columns: [{ name: "", type: "" }] },
          ],
        },
      ],
    });
    expect(names).toEqual({ s: { t: [] } });
  });
});
