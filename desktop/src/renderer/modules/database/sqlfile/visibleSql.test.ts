import { describe, expect, it } from "vitest";
import { hasHiddenSql, visibleSql } from "./visibleSql";

describe("SQL made safe to show", () => {
  it("keeps lines and tabs and leaves plain SQL alone", () => {
    const sql = "SELECT 1\n\tFROM t\nWHERE a = 'x'";
    expect(visibleSql(sql)).toBe(sql);
    expect(hasHiddenSql(sql)).toBe(false);
  });

  it("shows a bidi override and a zero-width character instead of hiding them (Trojan Source)", () => {
    const sql = "SELECT 'a\u202e' -- \u200bDROP";
    expect(visibleSql(sql)).toBe("SELECT 'a<U+202E>' -- <U+200B>DROP");
    expect(hasHiddenSql(sql)).toBe(true);
  });

  it("shows a carriage return and a NUL, and does not cut a long statement", () => {
    expect(visibleSql("a\r\nb\u0000")).toBe("a<U+000D>\nb<U+0000>");
    const long = `SELECT ${"x".repeat(5000)}`;
    expect(visibleSql(long)).toBe(long);
  });
});
