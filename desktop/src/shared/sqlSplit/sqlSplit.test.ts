import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";
import { runTarget, type SqlDialect, splitStatements, statementAt } from "./index";

// The table is shared with the Go classifier's test (internal/database/classify/split_fixture_test.go): one file, so the statement the
// editor runs at the cursor cannot drift from what the host splits.
const TABLE = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "../../../../internal/database/classify/testdata/split_cases.json");

interface Case {
  readonly name: string;
  readonly dialect: SqlDialect;
  readonly sql: string;
  readonly statements: readonly string[];
}

const table = JSON.parse(fs.readFileSync(TABLE, "utf8")) as { readonly cases: readonly Case[] };

describe("statement splitting, the table shared with the host", () => {
  it("reads the shared table", () => {
    expect(table.cases.length).toBeGreaterThan(80);
    expect(new Set(table.cases.map((c) => c.dialect))).toEqual(new Set(["postgres", "mysql"]));
  });

  for (const c of table.cases) {
    it(`${c.dialect}: ${c.name}`, () => {
      expect(splitStatements(c.sql, c.dialect).map((s) => s.text)).toEqual(c.statements);
    });
  }
});

describe("offsets", () => {
  it("count UTF-16 code units, so they index the editor's text", () => {
    const sql = "SELECT '😀;é'; SELECT 2";
    const [a, b] = splitStatements(sql, "postgres");
    expect(a && sql.slice(a.start, a.end)).toBe("SELECT '😀;é'");
    expect(b && sql.slice(b.start, b.end)).toBe("SELECT 2");
    expect(b?.start).toBe(sql.indexOf("SELECT 2"));
  });

  it("flags a statement the scanner cannot prove", () => {
    expect(splitStatements("SELECT 'abc", "postgres")[0]?.flagged).toBe(true);
    expect(splitStatements("SELECT 1", "postgres")[0]?.flagged).toBe(false);
    // The two readings of a backslash disagree where the statement ends.
    expect(splitStatements("SELECT 'a\\';b'", "mysql")[0]?.flagged).toBe(true);
  });
});

describe("which statement runs at the cursor", () => {
  const sql = "SELECT 1;\n\n-- two\nSELECT 2;\nSELECT 3";
  const at = (caret: number) => statementAt(splitStatements(sql, "postgres"), caret)?.text;

  it("is the statement the caret is in, comments included", () => {
    expect(at(0)).toBe("SELECT 1");
    expect(at(sql.indexOf("SELECT 2") + 3)).toBe("-- two\nSELECT 2");
    expect(at(sql.indexOf("-- two"))).toBe("-- two\nSELECT 2");
    expect(at(sql.length)).toBe("SELECT 3");
  });

  it("includes the caret right after the last character, before the semicolon", () => {
    expect(at("SELECT 1".length)).toBe("SELECT 1");
  });

  it("is the previous statement when the caret is in the blank text after a semicolon", () => {
    expect(at("SELECT 1;".length + 1)).toBe("SELECT 1");
  });

  it("is the next statement when the semicolon touches it", () => {
    const tight = splitStatements("a;b", "postgres");
    expect(statementAt(tight, 2)?.text).toBe("b");
  });

  it("is the first statement when the caret is before everything, and none when there is none", () => {
    const lead = splitStatements("  \n SELECT 1", "postgres");
    expect(statementAt(lead, 0)?.text).toBe("SELECT 1");
    expect(statementAt([], 0)).toBeNull();
  });

  it("runs the selection, as selected, instead of the statement", () => {
    const text = "SELECT 1; SELECT 2; SELECT 3";
    expect(runTarget(text, "postgres", { from: 0, to: 19 })).toEqual({ text: "SELECT 1; SELECT 2;", from: 0, to: 19 });
    expect(runTarget(text, "postgres", { from: 11, to: 11 })).toEqual({ text: "SELECT 2", from: 10, to: 18 });
  });

  it("runs nothing for a blank selection or a text with no statement", () => {
    expect(runTarget("SELECT 1", "postgres", { from: 0, to: 0 })?.text).toBe("SELECT 1");
    expect(runTarget("  \n ", "postgres", { from: 1, to: 3 })).toBeNull();
    expect(runTarget("-- only a comment", "mysql", { from: 0, to: 0 })).toBeNull();
    expect(runTarget("", "mysql", { from: 0, to: 0 })).toBeNull();
  });
});
