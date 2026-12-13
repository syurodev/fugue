import { EditorState } from "@codemirror/state";
import { describe, expect, it } from "vitest";
import { errorField, HIGHLIGHT_SCAN_LIMIT, markErrorEffect, sqlLanguage, statementDecorations } from "./sqlExtension";
import type { SqlEditorProps } from "./types";

const props = (statementAt: SqlEditorProps["statementAt"]): SqlEditorProps => ({
  dialect: "postgresql",
  schema: { public: { orders: ["id", "total"] } },
  defaultSchema: "public",
  statementAt,
  onRun: () => undefined,
  onRunAll: () => undefined,
});

const lineStarts = (state: EditorState, p: SqlEditorProps): number[] => {
  const out: number[] = [];
  const set = statementDecorations(state, p);
  set.between(0, state.doc.length, (from) => void out.push(from));
  return out;
};

describe("the statement the SQL editor draws as the one that runs", () => {
  const doc = "SELECT 1;\nSELECT 2,\n  3;\nSELECT 4";

  it("marks every line of the statement the splitter names, and nothing else", () => {
    const state = EditorState.create({ doc, selection: { anchor: 12 } });
    const found = lineStarts(
      state,
      props(() => ({ from: 10, to: 22 })),
    );
    expect(found).toEqual([10, 20]);
  });

  it("marks nothing when there is no statement or an empty one", () => {
    const state = EditorState.create({ doc });
    expect(
      lineStarts(
        state,
        props(() => null),
      ),
    ).toEqual([]);
    expect(
      lineStarts(
        state,
        props(() => ({ from: 5, to: 5 })),
      ),
    ).toEqual([]);
  });

  it("clamps a range that reaches past the buffer", () => {
    const state = EditorState.create({ doc: "SELECT 1" });
    expect(
      lineStarts(
        state,
        props(() => ({ from: 0, to: 9999 })),
      ),
    ).toEqual([0]);
  });

  it("leaves a very large buffer without the mark, rather than scanning it on every caret move", () => {
    const state = EditorState.create({ doc: "x".repeat(HIGHLIGHT_SCAN_LIMIT + 1) });
    let asked = 0;
    expect(
      lineStarts(
        state,
        props(() => {
          asked++;
          return { from: 0, to: 5 };
        }),
      ),
    ).toEqual([]);
    expect(asked).toBe(0);
  });

  it("asks the splitter with the buffer's text and the caret", () => {
    const state = EditorState.create({ doc, selection: { anchor: 15 } });
    const calls: [string, number][] = [];
    lineStarts(
      state,
      props((text, caret) => {
        calls.push([text, caret]);
        return null;
      }),
    );
    expect(calls).toEqual([[doc, 15]]);
  });
});

describe("the mark of the place a statement failed", () => {
  const withError = (doc: string, at: number | null) => EditorState.create({ doc, extensions: [errorField] }).update({ effects: markErrorEffect(at) }).state;
  const marks = (state: EditorState): [number, number][] => {
    const out: [number, number][] = [];
    state.field(errorField).between(0, state.doc.length, (from, to) => void out.push([from, to]));
    return out;
  };

  it("marks the character at the offset", () => {
    expect(marks(withError("SELECT * FROM missing_table", 14))).toEqual([[14, 15]]);
  });

  it("clamps an offset past the end to the last character, and marks nothing in an empty buffer", () => {
    expect(marks(withError("abc", 9999))).toEqual([[2, 3]]);
    expect(marks(withError("", 5))).toEqual([]);
    expect(marks(withError("abc", -3))).toEqual([[0, 1]]);
  });

  it("is cleared by null and by any edit", () => {
    const marked = withError("SELECT 1", 3);
    expect(marks(marked)).toHaveLength(1);
    expect(marks(marked.update({ effects: markErrorEffect(null) }).state)).toEqual([]);
    expect(marks(marked.update({ changes: { from: 8, insert: ";" } }).state)).toEqual([]);
  });
});

describe("the SQL language of the editor", () => {
  it("is built from the dialect and the names the owner gives", () => {
    for (const dialect of ["postgresql", "mysql", "mariadb", "standard"] as const) {
      expect(sqlLanguage({ ...props(() => null), dialect }).language.name).toBeTruthy();
    }
  });
});
