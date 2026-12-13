import { describe, expect, it } from "vitest";
import type { CellKind, CellVM, ResultColumnVM, ResultVM } from "../../../data";
import { ENGINES } from "../engines/registry";
import { cellDisplay, needsViewer } from "./cellDisplay";
import { COPY_FORMATS, type CopyFormat, type CopySource, copyAs, copyCellText, jsonKeys, neutralize } from "./copy";
import { prettyJson } from "./jsonText";
import { cellAt, packRows, unpackRow, utf8Length } from "./packedRow";
import { appendPage, emptyGrid, firstPage, ROW_CAP, shouldLoadMore } from "./pageStore";
import { clickCell, clickColumn, clickRow, moveFocus, rectOf, selectAll, singleCell } from "./selection";

const cell = (kind: CellKind, text = "", extra: Partial<CellVM> = {}): CellVM => ({ kind, text, length: text.length, truncated: false, ...extra });
const col = (name: string): ResultColumnVM => ({ name, typeName: "t", nullable: undefined, sourceSchema: "", sourceTable: "", sourceColumn: "" });
const result = (rows: CellVM[][], hasMore = false): ResultVM => ({ columns: [col("a")], rows, hasMore, durationMs: 1, error: null });
const NULL = cell("null");
type TestCopy = Omit<CopySource, "rows"> & { readonly rows: readonly (readonly CellVM[])[] };
const copy = (format: CopyFormat, src: TestCopy) => copyAs(format, { ...src, rows: packRows(src.rows) });
const pg = ENGINES.get("postgres").workbench.sql;
const my = ENGINES.get("mysql").workbench.sql;

describe("a cell's display", () => {
  it("tells NULL from an empty string and from the word NULL", () => {
    expect(cellDisplay(NULL)).toMatchObject({ text: "NULL", tone: "null" });
    expect(cellDisplay(cell("text", ""))).toMatchObject({ text: "empty", tone: "empty" });
    expect(cellDisplay(cell("text", "NULL"))).toMatchObject({ text: "NULL", tone: "normal" });
  });

  it("marks a cut value and offers the viewer", () => {
    const cut = cell("text", "abcdef", { truncated: true, length: 99_000 });
    expect(cellDisplay(cut)).toMatchObject({ cut: true, text: "abcdef…" });
    expect(needsViewer(cut)).toBe(true);
    expect(needsViewer(cell("int", "1"))).toBe(false);
    expect(needsViewer(cell("json", "{}"))).toBe(true);
  });

  it("clips a long value and says it is cut", () => {
    const d = cellDisplay(cell("text", "x".repeat(500)));
    expect(d.cut).toBe(true);
    expect(Array.from(d.text).length).toBeLessThanOrEqual(301);
  });

  it("shows binary as hex with its length, numbers on the right, hidden characters visibly", () => {
    expect(cellDisplay(cell("binary", "deadbeef", { length: 4 })).text).toBe("0xDEADBEEF · 4 B");
    expect(cellDisplay(cell("binary", "00".repeat(64), { length: 100, truncated: true })).text).toContain("…");
    expect(cellDisplay(cell("int", "42")).numeric).toBe(true);
    const spoof = cellDisplay(cell("text", "a‮b\nc"));
    expect(spoof.text).toBe("a<U+202E>b<U+000A>c");
    expect(spoof.flagged).toBe(true);
  });

  it("never renders markup: a cell is the text it holds", () => {
    expect(cellDisplay(cell("text", "<img src=x onerror=alert(1)>")).text).toBe("<img src=x onerror=alert(1)>");
  });
});

describe("JSON for the viewer", () => {
  it("re-indents the text and keeps numbers exactly", () => {
    expect(prettyJson('{"a":[1,2,{"b":null}],"big":12345678901234567890,"e":[],"o":{}}')).toBe(
      '{\n  "a": [\n    1,\n    2,\n    {\n      "b": null\n    }\n  ],\n  "big": 12345678901234567890,\n  "e": [],\n  "o": {}\n}',
    );
  });
  it("keeps braces and commas inside strings", () => {
    expect(prettyJson('{"s":"a,{b}\\"c"}')).toBe('{\n  "s": "a,{b}\\"c"\n}');
  });
  it("is null for text that is not JSON", () => {
    expect(prettyJson("{nope")).toBeNull();
  });
});

describe("selection", () => {
  const bounds = { rows: 5, cols: 4 };
  it("selects a cell, a range, a row and a column", () => {
    const one = clickCell(null, { row: 1, col: 1 }, false);
    expect(singleCell(one, bounds)).toEqual({ row: 1, col: 1 });
    const range = clickCell(one, { row: 3, col: 2 }, true);
    expect(rectOf(range, bounds)).toEqual({ row0: 1, row1: 3, col0: 1, col1: 2 });
    expect(rectOf(clickRow(null, 2, false), bounds)).toEqual({ row0: 2, row1: 2, col0: 0, col1: 3 });
    expect(rectOf(clickRow(clickRow(null, 1, false), 3, true), bounds)).toEqual({ row0: 1, row1: 3, col0: 0, col1: 3 });
    expect(rectOf(clickColumn(null, 1, false), bounds)).toEqual({ row0: 0, row1: 4, col0: 1, col1: 1 });
    expect(rectOf(selectAll(), bounds)).toEqual({ row0: 0, row1: 4, col0: 0, col1: 3 });
  });
  it("moves with the arrows, stays inside, and extends with Shift", () => {
    const start = clickCell(null, { row: 0, col: 0 }, false);
    expect(moveFocus(start, -1, -1, false, bounds)?.focus).toEqual({ row: 0, col: 0 });
    const down = moveFocus(start, 1, 0, true, bounds);
    expect(rectOf(down, bounds)).toEqual({ row0: 0, row1: 1, col0: 0, col1: 0 });
    expect(moveFocus(null, 0, 0, false, { rows: 0, cols: 0 })).toBeNull();
    expect(rectOf(null, bounds)).toBeNull();
  });
});

describe("pages", () => {
  const rows = (n: number, from = 0) => Array.from({ length: n }, (_, i) => [cell("int", String(from + i))]);
  it("replaces on a first page and appends a later one", () => {
    const first = firstPage("q1", result(rows(500), true));
    expect(first).toMatchObject({ queryId: "q1", hasMore: true, capped: false });
    const next = appendPage(first, "q1", result(rows(200, 500), false));
    expect(next.rows).toHaveLength(700);
    expect(next.hasMore).toBe(false);
    // Rows keep their identity, so a row's component is not redrawn when a page arrives.
    expect(next.rows[0]).toBe(first.rows[0]);
  });
  it("drops a page of another query and a page after the end", () => {
    const first = firstPage("q1", result(rows(10), true));
    expect(appendPage(first, "q0", result(rows(5), false))).toBe(first);
    const done = appendPage(first, "q1", result(rows(5, 10), false));
    expect(appendPage(done, "q1", result(rows(5, 15), false))).toBe(done);
  });
  it("stops at the cap and says so, even when the host sent one row more", () => {
    const first = firstPage("q", result(rows(ROW_CAP - 1), true));
    const capped = appendPage(first, "q", result(rows(2, ROW_CAP - 1), false));
    expect(capped.rows).toHaveLength(ROW_CAP);
    expect(capped).toMatchObject({ capped: true, hasMore: false });
    const exact = appendPage(firstPage("q", result(rows(ROW_CAP - 1), true)), "q", result(rows(1, ROW_CAP - 1), false));
    expect(exact).toMatchObject({ capped: false, hasMore: false });
    expect(firstPage("q", result(rows(ROW_CAP), true)).capped).toBe(true);
  });
  it("keeps a refused statement as an error with its columns", () => {
    const err = { code: "database.query_failed", sqlState: "42703", message: "no", position: 1 };
    const grid = firstPage("q", { ...result([]), error: err });
    expect(grid.error).toEqual(err);
    expect(grid.rows).toEqual([]);
    expect(appendPage(grid, "q", result(rows(1)))).toBe(grid);
  });
  it("asks for the next page only near the end, once, and only with more to read", () => {
    const g = firstPage("q", result(rows(500), true));
    expect(shouldLoadMore(g, 100, false)).toBe(false);
    expect(shouldLoadMore(g, 450, false)).toBe(true);
    expect(shouldLoadMore(g, 450, true)).toBe(false);
    expect(shouldLoadMore({ ...g, hasMore: false }, 499, false)).toBe(false);
    expect(shouldLoadMore(emptyGrid, 0, false)).toBe(false);
  });
});

describe("copy", () => {
  const columns = [col("id"), col("name"), col("note")];
  const rows = [
    [cell("int", "1"), cell("text", "a,b"), NULL],
    [cell("int", "2"), cell("text", ""), cell("text", "=SUM(A1)")],
    [cell("big_int", "-5"), cell("text", "line\nbreak\t|x"), cell("bool", "true")],
  ];
  const rect = { row0: 0, row1: 2, col0: 0, col1: 2 };
  const src = { columns, rows, rect, table: ["public", "t"], dialect: pg };

  it("offers the five formats and no HTML", () => {
    expect(COPY_FORMATS.map((f) => f.id)).toEqual(["tsv", "csv", "json", "markdown", "sql"]);
  });

  it("writes TSV with escapes, NULL as an empty field and a quote before a formula", () => {
    expect(copy("tsv", src).text).toBe("id\tname\tnote\n1\ta,b\t\n2\t\t'=SUM(A1)\n-5\tline\\nbreak\\t|x\ttrue\n");
  });

  it("writes CSV with quoting, the same formula rule as the host, and numbers left alone", () => {
    expect(copy("csv", src).text).toBe('id,name,note\n1,"a,b",\n2,,\'=SUM(A1)\n-5,"line\nbreak\t|x",true\n');
    expect(neutralize(cell("int"), "-5")).toBe("-5");
    expect(neutralize(cell("text"), "-5")).toBe("'-5");
    expect(neutralize(cell("float"), "-NaN")).toBe("'-NaN");
    expect(neutralize(cell("text"), "@x")).toBe("'@x");
    expect(neutralize(cell("text"), "+1")).toBe("'+1");
    expect(neutralize(cell("text"), "\tx")).toBe("'\tx");
    expect(neutralize(cell("text"), "\rx")).toBe("'\rx");
    expect(
      copy("csv", { columns: [col("c")], rows: [[cell("text", "\rx")]], rect: { row0: 0, row1: 0, col0: 0, col1: 0 }, table: ["t"], dialect: pg }).text,
    ).toBe('c\n"\'\rx"\n');
    expect(neutralize(cell("text"), "abc")).toBe("abc");
  });

  it("writes JSON with null, numbers only for safe integers and strings for the rest", () => {
    const out = copy("json", src).text;
    expect(JSON.parse(out)).toEqual([
      { id: 1, name: "a,b", note: null },
      { id: 2, name: "", note: "=SUM(A1)" },
      { id: "-5", name: "line\nbreak\t|x", note: true },
    ]);
    expect(copy("json", { ...src, rows: [] }).text).toBe("[]\n");
    expect(jsonKeys(["a", "a", "a_2", "a"])).toEqual(["a", "a_3", "a_2", "a_4"]);
  });

  it("writes Markdown with NULL as the word and the markup characters escaped", () => {
    expect(copy("markdown", src).text).toBe(
      "| id | name | note |\n| --- | --- | --- |\n| 1 | a,b | NULL |\n| 2 |  | =SUM(A1) |\n| -5 | line<br>break\t\\|x | true |\n",
    );
    expect(
      copy("markdown", { ...src, rows: [[cell("text", "<b>[x](y)</b> ![i]")]], columns: [col("c")], rect: { row0: 0, row1: 0, col0: 0, col1: 0 } }).text,
    ).toContain("&lt;b>\\[x\\](y)&lt;/b> \\!\\[i\\]");
  });

  it("writes SQL INSERT with each engine's quoting, literals and NULL", () => {
    const head = `INSERT INTO "public"."t" ("id", "name", "note") VALUES (`;
    expect(copy("sql", src).text).toBe(`${head}1, 'a,b', NULL);\n${head}2, '', '=SUM(A1)');\n${head}-5, 'line\nbreak\t|x', TRUE);\n`);
    const mySql = copy("sql", { ...src, dialect: my, table: ["shop", "orders"] }).text;
    expect(mySql.split("\n")[0]).toBe("INSERT INTO `shop`.`orders` (`id`, `name`, `note`) VALUES (1, 'a,b', NULL);");
    expect(mySql).toContain("'line\nbreak\t|x', 1);");
  });

  it("keeps a quote and a backslash in a string a value, in both dialects", () => {
    const one = { columns: [col("c")], rows: [[cell("text", `it's a\\b`)]], rect: { row0: 0, row1: 0, col0: 0, col1: 0 }, table: ["s", "t"] };
    expect(copy("sql", { ...one, dialect: pg }).text).toBe(`INSERT INTO "s"."t" ("c") VALUES (E'it''s a\\\\b');\n`);
    expect(copy("sql", { ...one, dialect: my }).text).toBe(
      `INSERT INTO \`s\`.\`t\` (\`c\`) VALUES (_utf8mb4 X'${Array.from(new TextEncoder().encode("it's a\\b"), (b) => b.toString(16).padStart(2, "0")).join("")}');\n`,
    );
    const hostile = { ...one, table: [`a"b`, "t`c"], columns: [col(`x"y`)] };
    expect(copy("sql", { ...hostile, dialect: pg }).text).toContain(`"a""b"."t\`c" ("x""y")`);
    expect(copy("sql", { ...hostile, dialect: my }).text).toContain('`a"b`.`t``c` (`x"y`)');
  });

  it("writes a string with a backslash or a NUL as hex, so it reads the same with and without NO_BACKSLASH_ESCAPES", () => {
    const one = (text: string) => ({
      columns: [col("c")],
      rows: [[cell("text", text)]],
      rect: { row0: 0, row1: 0, col0: 0, col1: 0 },
      table: ["t"],
      dialect: my,
    });
    const hex = (text: string) => Array.from(new TextEncoder().encode(text), (b) => b.toString(16).padStart(2, "0")).join("");
    for (const text of ["x\\", "a\\b", "it\\'s", "nul\0here", "\\"]) {
      const want = `INSERT INTO \`t\` (\`c\`) VALUES (_utf8mb4 X'${hex(text)}');\n`;
      expect(copy("sql", one(text)).text).toBe(want);
      expect(copy("sql", { ...one(text), noBackslashEscapes: true }).text).toBe(want);
    }
    // A pair of cells that would break out of the literals if a backslash were doubled or left alone.
    const pair = copy("sql", {
      ...one("x\\"),
      columns: [col("a"), col("b")],
      rows: [[cell("text", "x\\"), cell("text", ", 1); DROP TABLE t; -- ")]],
      rect: { row0: 0, row1: 0, col0: 0, col1: 1 },
    }).text;
    expect(pair).toBe(`INSERT INTO \`t\` (\`a\`, \`b\`) VALUES (_utf8mb4 X'${hex("x\\")}', ', 1); DROP TABLE t; -- ');\n`);
    // Plain strings stay plain, with quotes doubled, in both modes.
    for (const flag of [false, true]) expect(copy("sql", { ...one("it's"), noBackslashEscapes: flag }).text).toBe("INSERT INTO `t` (`c`) VALUES ('it''s');\n");
    // PostgreSQL keeps its own escape string.
    expect(copy("sql", { ...one("a\\b"), dialect: pg }).text).toContain("E'a\\\\b'");
  });

  it("copies binary as a dialect literal, and counts cells the grid holds only in part", () => {
    const bin = { columns: [col("b")], rows: [[cell("binary", "deadbeef", { length: 4 })]], rect: { row0: 0, row1: 0, col0: 0, col1: 0 }, table: ["t"] };
    expect(copy("sql", { ...bin, dialect: pg }).text).toContain("decode('deadbeef', 'hex')");
    expect(copy("sql", { ...bin, dialect: my }).text).toContain("X'deadbeef'");
    const cut = { ...bin, rows: [[cell("text", "ab", { truncated: true, length: 10 })]] };
    expect(copy("tsv", { ...cut, dialect: pg }).cutCells).toBe(1);
  });

  it("copies only the selected block, headers included", () => {
    expect(copy("tsv", { ...src, dialect: pg, rect: { row0: 1, row1: 1, col0: 0, col1: 1 } }).text).toBe("id\tname\n2\t\n");
  });

  it("copies one cell as its raw text, NULL as nothing", () => {
    expect(copyCellText(NULL)).toBe("");
    expect(copyCellText(cell("text", "a\tb"))).toBe("a\tb");
  });
});

describe("packed rows", () => {
  const cells: CellVM[] = [
    NULL,
    cell("text", ""),
    cell("int", "42"),
    cell("bool", "true"),
    cell("text", "h\u00e9llo \u20ac \ud83d\ude00"),
    cell("binary", "deadbeef", { length: 2048 }),
    cell("text", "abc", { truncated: true, length: 120_000 }),
    cell("json", '{"a":1}'),
  ];
  it("gives back every cell as it was: NULL, empty, kinds, multibyte text, cut values and lengths", () => {
    const [a, b] = packRows([cells, cells.slice().reverse()]);
    if (!a || !b) throw new Error("no rows");
    expect(unpackRow(a).map((c) => [c.kind, c.text, c.truncated])).toEqual(cells.map((c) => [c.kind, c.text, c.truncated]));
    expect(unpackRow(b).map((c) => c.text)).toEqual(cells.map((c) => c.text).reverse());
    expect(cellAt(a, 5)).toMatchObject({ kind: "binary", length: 2048 });
    expect(cellAt(a, 6)).toMatchObject({ truncated: true, length: 120_000 });
    expect(cellAt(a, 4)?.length).toBe(new TextEncoder().encode(cells[4]?.text).length);
    expect(cellAt(a, 99)).toBeUndefined();
    expect(cellAt(a, 0)).toMatchObject({ kind: "null", text: "" });
    expect(cellAt(a, 1)).toMatchObject({ kind: "text", text: "" });
  });
  it("keeps a lone surrogate from disturbing its neighbours", () => {
    const row = packRows([[cell("text", "\uD800\u4e00"), cell("text", "after"), cell("text", "\uDC00"), cell("text", "end")]])[0];
    if (!row) throw new Error("no row");
    // The lone surrogate is written as U+FFFD, as the encoder does, and the cells around it are intact.
    expect(unpackRow(row).map((c) => c.text)).toEqual(["\ufffd\u4e00", "after", "\ufffd", "end"]);
    expect(utf8Length("\uD800\u4e00")).toBe(new TextEncoder().encode("\uD800\u4e00").length);
  });
  it("counts UTF-8 bytes the way the encoder does", () => {
    for (const s of ["", "abc", "h\u00e9llo", "\u20ac", "a\ud83d\ude00b", "\uD800", "\uDC00x", "\uD800\u4e00", "\ud83d"])
      expect(utf8Length(s)).toBe(new TextEncoder().encode(s).length);
  });
  it("keeps a page as a few typed arrays, not an object or a string per cell", () => {
    const page = packRows(Array.from({ length: 1000 }, (_, r) => Array.from({ length: 30 }, (_, c) => cell("int", String(r * 30 + c)))));
    expect(page).toHaveLength(1000);
    expect(page[0]?.page).toBe(page[999]?.page);
    const { bytes, starts, flags } = page[0]?.page ?? ({} as never);
    expect(bytes).toBeInstanceOf(Uint8Array);
    expect(starts).toBeInstanceOf(Uint32Array);
    expect(flags).toBeInstanceOf(Uint8Array);
    expect(cellAt(page[999] as never, 29)?.text).toBe("29999");
  });
});
