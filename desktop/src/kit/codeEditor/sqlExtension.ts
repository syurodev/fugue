// The SQL half of the file editor (FUG-293): the dialect's language with its schema for completion, the statement at the caret drawn as the one
// Run executes, Ctrl or Cmd with Enter, and the mark of the place a statement failed. Everything that changes while an editor lives sits in a
// compartment, so a new schema (the catalog arrived) does not rebuild the view or lose the caret and the undo history.

import { autocompletion, closeBrackets, completionKeymap } from "@codemirror/autocomplete";
import { MariaSQL, MySQL, PostgreSQL, type SQLDialect, type SQLNamespace, StandardSQL, sql } from "@codemirror/lang-sql";
import type { LanguageSupport } from "@codemirror/language";
import { Compartment, type EditorState, type Extension, StateEffect, StateField } from "@codemirror/state";
import { Decoration, type DecorationSet, EditorView, keymap, ViewPlugin, type ViewUpdate } from "@codemirror/view";
import type { SqlEditorDialect, SqlEditorProps } from "./types";

const DIALECTS: Readonly<Record<SqlEditorDialect, SQLDialect>> = { postgresql: PostgreSQL, mysql: MySQL, mariadb: MariaSQL, standard: StandardSQL };

/** The most characters of text the statement highlight scans on every caret move; a larger buffer is left without one rather than slow typing. */
export const HIGHLIGHT_SCAN_LIMIT = 200_000;

/** The compartment of the language and its completion: reconfigured when the schema or the dialect changes. */
export const sqlLanguageSlot = new Compartment();
/** The compartment of the keys, the marks and the popup: set when the editor mounts, with the owner's current props. */
export const sqlRuntimeSlot = new Compartment();

export function sqlLanguage(props: SqlEditorProps): LanguageSupport {
  return sql({ dialect: DIALECTS[props.dialect], schema: props.schema as SQLNamespace, defaultSchema: props.defaultSchema, upperCaseKeywords: true });
}

const statementLine = Decoration.line({ class: "cm-sql-statement" });

/** The lines of the statement at the caret; empty when the buffer is too large to scan or has no statement. */
export function statementDecorations(state: EditorState, props: SqlEditorProps): DecorationSet {
  if (state.doc.length > HIGHLIGHT_SCAN_LIMIT) return Decoration.none;
  const range = props.statementAt(state.doc.toString(), state.selection.main.head);
  if (!range || range.to <= range.from) return Decoration.none;
  const first = state.doc.lineAt(Math.min(range.from, state.doc.length)).number;
  const last = state.doc.lineAt(Math.min(range.to, state.doc.length)).number;
  const lines = [];
  for (let n = first; n <= last; n++) lines.push(statementLine.range(state.doc.line(n).from));
  return Decoration.set(lines);
}

/** Draws the statement at the caret. The plugin reads the owner's current props on every update, so the splitter and the rules stay the owner's. */
function statementPlugin(props: () => SqlEditorProps): Extension {
  return ViewPlugin.fromClass(
    class {
      decorations: DecorationSet;
      constructor(view: EditorView) {
        this.decorations = statementDecorations(view.state, props());
      }
      update(update: ViewUpdate) {
        if (update.docChanged || update.selectionSet) this.decorations = statementDecorations(update.state, props());
      }
    },
    { decorations: (plugin) => plugin.decorations },
  );
}

const setError = StateEffect.define<number | null>();
const errorMark = Decoration.mark({ class: "cm-sql-error" });

/** One mark where a statement failed: the character at the offset (the end of the buffer has none, so the line's last character is marked). Any edit clears it. */
export const errorField = StateField.define<DecorationSet>({
  create: () => Decoration.none,
  update(marks, tr) {
    for (const effect of tr.effects) {
      if (!effect.is(setError)) continue;
      if (effect.value === null) return Decoration.none;
      const at = Math.min(Math.max(effect.value, 0), tr.state.doc.length);
      const from = at >= tr.state.doc.length ? Math.max(at - 1, 0) : at;
      const to = Math.min(from + 1, tr.state.doc.length);
      return to > from ? Decoration.set([errorMark.range(from, to)]) : Decoration.none;
    }
    return tr.docChanged ? Decoration.none : marks;
  },
  provide: (field) => EditorView.decorations.from(field),
});

export const markErrorEffect = (at: number | null) => setError.of(at);

/** Run and Run All keys, and completion. They sit before the default keymap, so Enter with Ctrl or Cmd never inserts a line. */
export function sqlKeymap(props: () => SqlEditorProps): Extension {
  return keymap.of([
    {
      key: "Mod-Enter",
      preventDefault: true,
      run: () => {
        props().onRun();
        return true;
      },
    },
    {
      key: "Mod-Shift-Enter",
      preventDefault: true,
      run: () => {
        props().onRunAll();
        return true;
      },
    },
    ...completionKeymap,
  ]);
}

/** The colours are tokens of the theme, so light and dark follow the page. */
const sqlTheme = EditorView.theme({
  ".cm-sql-statement": { backgroundColor: "var(--hover-wash)", boxShadow: "inset 2px 0 0 var(--link)" },
  ".cm-sql-error": {
    textDecoration: "underline wavy",
    textDecorationColor: "var(--status-danger)",
    textUnderlineOffset: "3px",
    backgroundColor: "var(--tone-danger-bg)",
  },
  ".cm-tooltip": { backgroundColor: "var(--surface-raised)", border: "1px solid var(--border-subtle)", borderRadius: "var(--radius-md)", color: "var(--fg)" },
  ".cm-tooltip-autocomplete > ul": { fontFamily: "var(--font-mono)", fontSize: "var(--text-code-small)", maxHeight: "16rem" },
  ".cm-tooltip-autocomplete > ul > li": { padding: "var(--space-xs) var(--space-sm)" },
  ".cm-tooltip-autocomplete > ul > li[aria-selected]": { backgroundColor: "var(--selected-wash)", color: "var(--fg)" },
  ".cm-completionDetail": { color: "var(--fg-subtle)", marginLeft: "var(--space-sm)", fontStyle: "normal" },
  ".cm-completionIcon": { display: "none" },
});

/** The fixed part of the SQL editor: key bindings, the statement mark, the error mark, the completion popup and its theme. */
export function sqlExtensions(props: () => SqlEditorProps): Extension[] {
  return [sqlKeymap(props), statementPlugin(props), errorField, autocompletion({ icons: false }), closeBrackets(), sqlTheme];
}
