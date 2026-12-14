import { describe, expect, it } from "vitest";
import type { CellVM, ResultColumnVM, TableDescriptionVM, TableForeignKeyVM } from "../../../data";
import { browseRequest, exportSql, fkJump, fkLinksByColumn, nextSort, sortIndexOf } from "./browseModel";
import { closeConnectionTabs, closeTab, MAX_TABS, noTabs, openTab, type TableTab } from "./tabs";

const id = (name: string) => ({ name, display: name });
const col = (name: string): ResultColumnVM => ({ name, typeName: "t", nullable: undefined, sourceSchema: "", sourceTable: "", sourceColumn: "" });
const cell = (kind: CellVM["kind"], text: string, truncated = false): CellVM => ({ kind, text, length: text.length, truncated });

const fk = (over: Partial<TableForeignKeyVM> = {}): TableForeignKeyVM => ({
  name: "orders_customer_fk",
  outgoing: true,
  schema: id("public"),
  table: id("orders"),
  columns: [id("customer_id")],
  refSchema: id("public"),
  refTable: id("customers"),
  refColumns: [id("id")],
  onUpdate: "",
  onDelete: "",
  ...over,
});
const table = (foreignKeys: TableForeignKeyVM[]): TableDescriptionVM => ({
  schema: id("public"),
  name: id("orders"),
  kind: "table",
  comment: "",
  columns: ["id", "customer_id", "note"].map((n, i) => ({
    name: id(n),
    ordinal: i + 1,
    type: "int",
    nullable: true,
    defaultExpression: "",
    hasDefault: false,
    generated: "",
    comment: "",
    sensitive: false,
  })),
  primaryKey: null,
  uniqueKeys: [],
  indexes: [],
  foreignKeys,
  referencedBy: [],
  estimatedRows: -1,
  warnings: [],
});
const columns = [col("id"), col("customer_id"), col("note")];

describe("sort requests", () => {
  it("cycles ascending, descending, none, and starts another column ascending", () => {
    const a = nextSort(null, 2);
    expect(a).toEqual({ col: 2, desc: false });
    const d = nextSort(a, 2);
    expect(d).toEqual({ col: 2, desc: true });
    expect(nextSort(d, 2)).toBeNull();
    expect(nextSort(d, 0)).toEqual({ col: 0, desc: false });
  });

  it("sends an index into the described columns, never a name", () => {
    const req = browseRequest({
      sessionId: "s",
      workspaceId: "w",
      schema: "public",
      table: "orders",
      filter: "id > 1",
      sort: { col: 2, desc: true },
      columns,
      description: table([]),
      pageRows: 500,
    });
    expect(req).toMatchObject({ filter: "id > 1", sortColumn: 2, sortDesc: true, pageRows: 500, schema: "public", table: "orders" });
    expect(Object.values(req).some((v) => typeof v === "string" && v.includes("ORDER"))).toBe(false);
  });

  it("finds the column by its exact name, so a reordered result still sorts the right column", () => {
    expect(sortIndexOf(table([]), col("note"))).toBe(2);
    expect(sortIndexOf(table([]), col("alias"))).toBeNull();
    const req = browseRequest({
      sessionId: "s",
      workspaceId: "w",
      schema: "p",
      table: "t",
      filter: "",
      sort: { col: 0, desc: false },
      columns: [col("note")],
      description: table([]),
      pageRows: 10,
    });
    expect(req.sortColumn).toBe(2);
  });

  it("drops a sort it cannot place and sends none when unsorted", () => {
    const base = { sessionId: "s", workspaceId: "w", schema: "p", table: "t", filter: "", columns, description: undefined, pageRows: 10 };
    expect(browseRequest({ ...base, sort: { col: 1, desc: true } })).toMatchObject({ sortColumn: null, sortDesc: false });
    expect(browseRequest({ ...base, sort: null })).toMatchObject({ sortColumn: null, sortDesc: false });
  });
});

describe("foreign key jump", () => {
  it("links every column of a key that is in the result", () => {
    const links = fkLinksByColumn(table([fk()]), columns);
    expect([...links.keys()]).toEqual([1]);
    expect(links.get(1)?.fk.name).toBe("orders_customer_fk");
    expect(fkLinksByColumn(table([fk({ columns: [id("gone")] })]), columns).size).toBe(0);
    expect(fkLinksByColumn(table([fk({ outgoing: false })]), columns).size).toBe(0);
    expect(fkLinksByColumn(undefined, columns).size).toBe(0);
  });

  it("asks for the referenced table with the key's name and the bound values, not a filter", () => {
    const link = fkLinksByColumn(table([fk()]), columns).get(1);
    if (!link) throw new Error("no link");
    const row = [cell("int", "1"), cell("int", "42"), cell("text", "x")];
    const jump = fkJump(link, row, { schema: "public", table: "orders" });
    expect(jump).toEqual({
      schema: "public",
      table: "customers",
      request: { sourceSchema: "public", sourceTable: "orders", foreignKey: "orders_customer_fk", values: [row[1]] },
    });
    const req = browseRequest({
      sessionId: "s",
      workspaceId: "w",
      schema: "public",
      table: "customers",
      filter: "typed text",
      sort: null,
      columns,
      description: undefined,
      pageRows: 500,
      fkJump: jump?.request,
    });
    expect(req.filter).toBe("");
    expect(req.fkJump?.values).toEqual([row[1]]);
  });

  it("builds a composite key in the key's order", () => {
    const composite = fk({ columns: [id("note"), id("id")], refColumns: [id("a"), id("b")] });
    const link = fkLinksByColumn(table([composite]), columns).get(0);
    const row = [cell("int", "7"), cell("int", "42"), cell("text", "n")];
    expect(link && fkJump(link, row, { schema: "p", table: "t" })?.request.values).toEqual([row[2], row[0]]);
  });

  it("does not jump from a NULL or a cut key", () => {
    const link = fkLinksByColumn(table([fk()]), columns).get(1);
    if (!link) throw new Error("no link");
    expect(fkJump(link, [cell("int", "1"), cell("null", ""), cell("text", "x")], { schema: "p", table: "t" })).toBeNull();
    expect(fkJump(link, [cell("int", "1"), cell("text", "ab", true), cell("text", "x")], { schema: "p", table: "t" })).toBeNull();
  });
});

describe("table tabs", () => {
  it("opens the same table of two databases as two tabs (FUG-316)", () => {
    const base: Omit<TableTab, "id"> = {
      connectionId: "c1",
      workspaceId: "w",
      database: "orders",
      schema: "public",
      table: "t",
      schemaDisplay: "public",
      tableDisplay: "t",
      fkJump: null,
      kind: "table",
    };
    const two = openTab(openTab(noTabs, base, 1), { ...base, database: "reporting" }, 2);
    expect(two.tabs.map((t) => t.database)).toEqual(["orders", "reporting"]);
    expect(openTab(two, base, 3).tabs).toHaveLength(2);
  });

  const tab = (name: string, fkJump: TableTab["fkJump"] = null): Omit<TableTab, "id"> => ({
    connectionId: "c1",
    workspaceId: "w",
    database: "",
    schema: "public",
    table: name,
    schemaDisplay: "public",
    tableDisplay: name,
    fkJump,
    kind: "table",
  });
  it("opens a table once and shows its tab again", () => {
    const one = openTab(noTabs, tab("a"), 1);
    const again = openTab(openTab(one, tab("b"), 2), tab("a"), 3);
    expect(again.tabs).toHaveLength(2);
    expect(again.activeId).toBe(one.activeId);
  });
  it("opens a jump in a tab of its own, even for a table already open", () => {
    const jump = { sourceSchema: "s", sourceTable: "t", foreignKey: "fk", values: [] };
    const s = openTab(openTab(noTabs, tab("a"), 1), tab("a", jump), 2);
    expect(s.tabs).toHaveLength(2);
    expect(s.activeId).toBe(s.tabs[1]?.id);
    expect(openTab(s, tab("a", jump), 3).tabs).toHaveLength(3);
  });
  it("makes room by closing the oldest tab that is not active", () => {
    let s = noTabs;
    for (let i = 0; i < MAX_TABS + 2; i++) s = openTab(s, tab(`t${i}`), i);
    expect(s.tabs).toHaveLength(MAX_TABS);
    expect(s.tabs[0]?.table).toBe("t2");
    expect(s.tabs.at(-1)?.table).toBe(`t${MAX_TABS + 1}`);
  });
  it("closes a tab and moves to its left neighbour", () => {
    let s = openTab(openTab(openTab(noTabs, tab("a"), 1), tab("b"), 2), tab("c"), 3);
    s = closeTab(s, s.tabs[2]?.id ?? "");
    expect(s.activeId).toBe(s.tabs[1]?.id);
    expect(closeTab(s, "missing")).toBe(s);
    s = closeTab(closeTab(s, s.tabs[1]?.id ?? ""), s.tabs[0]?.id ?? "");
    expect(s).toEqual(noTabs);
  });
  it("closes the tabs of a deleted connection", () => {
    const s = openTab(noTabs, tab("a"), 1);
    expect(closeConnectionTabs(s, "c1")).toEqual(noTabs);
    expect(closeConnectionTabs(s, "other")).toBe(s);
  });
});

describe("export statement", () => {
  const t = { schema: "public", table: 'or"ders' };
  it("is the whole table, under the applied filter, in the shown sort, with exact quoted names", () => {
    expect(exportSql("postgres", t, "", null)).toBe('SELECT * FROM "public"."or""ders"');
    expect(exportSql("postgres", t, " total > 1 -- note ", { column: 'tot"al', desc: true })).toBe(
      'SELECT * FROM "public"."or""ders" WHERE (total > 1 -- note\n) ORDER BY "tot""al" DESC',
    );
    expect(exportSql("mysql", { schema: "shop", table: "o`" }, "a = 1", { column: "c`", desc: false })).toBe(
      "SELECT * FROM `shop`.`o``` WHERE (a = 1\n) ORDER BY `c```",
    );
  });
});
