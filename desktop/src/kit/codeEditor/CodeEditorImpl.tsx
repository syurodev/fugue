import { closeBrackets, closeBracketsKeymap } from "@codemirror/autocomplete";
import { defaultKeymap, history, historyKeymap } from "@codemirror/commands";
import { bracketMatching, indentOnInput, syntaxHighlighting } from "@codemirror/language";
import { MergeView } from "@codemirror/merge";
import { closeSearchPanel, findNext, findPrevious, highlightSelectionMatches, openSearchPanel, search, searchPanelOpen } from "@codemirror/search";
import { Compartment, EditorState, type Extension, StateEffect, Text, Transaction } from "@codemirror/state";
import { drawSelection, EditorView, highlightActiveLine, highlightActiveLineGutter, highlightSpecialChars, keymap, lineNumbers } from "@codemirror/view";
import { useEffect, useImperativeHandle, useRef, useState } from "react";
import { cn } from "../cn";
import { FindBar, GoToBar, goToLine } from "./bars";
import { acceptAllSplit, acceptAllUnified, diffKey, hunkCount, rejectAllSplit, rejectAllUnified, splitControls, undoableAccept, unifiedDiff } from "./diffView";
import { loadLanguage } from "./languages";
import { sqlExtensions, sqlLanguage, sqlLanguageSlot, sqlRuntimeSlot } from "./sqlExtension";
import { sqlHandle } from "./sqlHandle";
import { refreshTemplate, templateExtensions } from "./templateVariables";
import { minimalChange } from "./textDiff";
import { editorTheme, highlightStyle } from "./theme";
import type { CodeEditorHandle, CodeEditorProps, CodeEditorSnapshot, DefinitionAt, SqlEditorProps } from "./types";

// One compartment each for what changes while an editor lives: the language (loaded on demand), read-only, and the
// handlers of the current owner (a snapshot restored into a new view must not call the previous owner's closures).
const languageSlot = new Compartment();
const readOnlySlot = new Compartment();
const handlerSlot = new Compartment();
const diffSlot = new Compartment();
const templateSlot = new Compartment();

/** The width of the column of hunk controls between the two sides; it is outside both editors, so their theme does not reach it. */
const revertColumn = new CSSStyleSheet();
revertColumn.replaceSync(".cm-merge-revert { width: 4rem; }");

/** Where a definition is asked: a zero-based line and a character counted in UTF-16 code units, as the language server counts. */
function definitionAt(state: EditorState, pos: number): DefinitionAt {
  const line = state.doc.lineAt(pos);
  return { line: line.number - 1, character: pos - line.from };
}

const clamp = (n: number, max: number): number => Math.min(Math.max(Number.isFinite(n) ? n : 0, 0), max);

interface Handlers {
  onModifiedChange: ((modified: boolean) => void) | undefined;
  onUserEdit: (() => void) | undefined;
  onSave: (() => void) | undefined;
  onViewChange: (() => void) | undefined;
  onGoToDefinition: ((at: DefinitionAt) => void) | undefined;
  onModEnter: (() => void) | undefined;
  /** The diff's hunk count may have changed: tell the owner if it did. */
  reportHunks(): void;
  /** The bars above the editor need to draw again. */
  refresh(): void;
  openFind(replace: boolean): void;
  openGoTo(): void;
  /** Escape: closes the bar that is open; false when none is. */
  closeBars(): boolean;
}

function baseExtensions(preserveCr: boolean): Extension[] {
  return [
    lineNumbers(),
    highlightActiveLineGutter(),
    highlightSpecialChars(),
    history(),
    drawSelection(),
    indentOnInput(),
    bracketMatching(),
    closeBrackets(),
    highlightActiveLine(),
    highlightSelectionMatches(),
    syntaxHighlighting(highlightStyle),
    editorTheme,
    // The find bar is drawn by the component above the editor; CodeMirror only needs to know a search is open, to mark the matches.
    search({ top: true, createPanel: () => ({ dom: document.createElement("div"), top: true }) }),
    ...(preserveCr ? [EditorState.lineSeparator.of("\n")] : []),
    languageSlot.of([]),
    sqlLanguageSlot.of([]),
    sqlRuntimeSlot.of([]),
    readOnlySlot.of([]),
    handlerSlot.of([]),
    undoableAccept,
    diffSlot.of([]),
    templateSlot.of([]),
  ];
}

/** The keys: CodeMirror's defaults and history, plus the ones of this editor. No vim and no other keymap pack (FE-16). */
function ownKeymap(handlers: () => Handlers): Extension {
  return keymap.of([
    {
      key: "Mod-Enter",
      preventDefault: true,
      run: () => {
        const handler = handlers().onModEnter;
        if (!handler) return false;
        handler();
        return true;
      },
    },
    {
      key: "Mod-s",
      preventDefault: true,
      run: () => {
        handlers().onSave?.();
        return true;
      },
    },
    {
      key: "Mod-f",
      run: () => {
        handlers().openFind(false);
        return true;
      },
    },
    {
      key: "Mod-h",
      run: () => {
        handlers().openFind(true);
        return true;
      },
    },
    {
      key: "Ctrl-g",
      run: () => {
        handlers().openGoTo();
        return true;
      },
    },
    { key: "F3", run: findNext, shift: findPrevious },
    {
      key: "F12",
      preventDefault: true,
      run: (view) => {
        const handler = handlers().onGoToDefinition;
        if (!handler) return false;
        handler(definitionAt(view.state, view.state.selection.main.head));
        return true;
      },
    },
    { key: "Escape", run: () => handlers().closeBars() },
    ...closeBracketsKeymap,
    ...defaultKeymap,
    ...historyKeymap,
  ]);
}

function dynamicExtensions(handlers: () => Handlers, baselineRef: { current: Text }, tracker: { modified: boolean }, label: string | undefined): Extension {
  return [
    ownKeymap(handlers),
    ...(label ? [EditorView.contentAttributes.of({ "aria-label": label })] : []),
    EditorView.domEventHandlers({
      scroll: () => void handlers().onViewChange?.(),
      // Ctrl or Cmd with the primary button on a name: go to its definition (file editor §6).
      mousedown: (event, view) => {
        const handler = handlers().onGoToDefinition;
        if (!handler || event.button !== 0 || !(event.ctrlKey || event.metaKey)) return false;
        const pos = view.posAtCoords({ x: event.clientX, y: event.clientY });
        if (pos === null) return false;
        event.preventDefault();
        handler(definitionAt(view.state, pos));
        return true;
      },
    }),
    EditorView.updateListener.of((update) => {
      if (update.selectionSet) handlers().onViewChange?.();
      if (update.docChanged || update.transactions.some((tr) => tr.effects.length > 0)) handlers().reportHunks();
      const searching = searchPanelOpen(update.state);
      if (searching !== searchPanelOpen(update.startState) || (searching && (update.docChanged || update.selectionSet))) handlers().refresh();
      if (!update.docChanged) return;
      // A reload is not typing: its caller says whether the buffer is clean after it.
      if (update.transactions.every((tr) => tr.annotation(Transaction.remote))) return;
      const next = !update.state.doc.eq(baselineRef.current);
      if (next !== tracker.modified) {
        tracker.modified = next;
        handlers().onModifiedChange?.(next);
      }
      if (update.transactions.some((tr) => tr.annotation(Transaction.userEvent) !== undefined)) handlers().onUserEdit?.();
    }),
  ];
}

interface Carried {
  readonly text: string;
  readonly caret: number;
  readonly scrollTop: number;
}

/** The editor that holds the buffer: one `EditorView`, or the right-hand view of a side-by-side `MergeView`. */
interface Mounted {
  readonly view: EditorView;
  readonly merge: MergeView | null;
  destroy(): void;
}

/** The common extensions of the read-only left side of a side-by-side diff. */
const baselineSideExtensions = (preserveCr: boolean): Extension[] => [
  lineNumbers(),
  syntaxHighlighting(highlightStyle),
  editorTheme,
  ...(preserveCr ? [EditorState.lineSeparator.of("\n")] : []),
  EditorState.readOnly.of(true),
  EditorView.editable.of(false),
];

/** The CodeMirror 6 editor (FE-01). A chunk of its own: nothing outside `kit/codeEditor` imports it statically. */
export default function CodeEditorImpl({
  text,
  snapshot,
  fileName,
  readOnly = false,
  preserveCarriageReturns = false,
  caret = 0,
  scrollTop = 0,
  onModifiedChange,
  onUserEdit,
  onSave,
  onViewChange,
  onGoToDefinition,
  variables,
  onModEnter,
  sql,
  diff,
  onHunksChange,
  ref,
  className,
  "aria-label": ariaLabel,
}: CodeEditorProps) {
  const host = useRef<HTMLDivElement>(null);
  const view = useRef<EditorView | null>(null);
  const merge = useRef<MergeView | null>(null);
  const baseline = useRef<Text>(Text.empty);
  const [bars, setBars] = useState({ find: false, replace: false, goto: false, focus: 0 });
  const [, refresh] = useState(0);
  const tracker = useRef({ modified: false, hunks: 0 });
  const ui = useRef({
    refresh: () => {
      const open = view.current ? searchPanelOpen(view.current.state) : false;
      setBars((b) => (b.find === open ? b : { ...b, find: open }));
      refresh((n) => n + 1);
    },
    openFind: (replace: boolean) => {
      const v = view.current;
      if (!v) return;
      openSearchPanel(v);
      setBars((b) => ({ ...b, find: true, replace: replace || (b.find && b.replace), focus: b.focus + 1 }));
    },
    openGoTo: () => setBars((b) => ({ ...b, goto: true, focus: b.focus + 1 })),
    closeBars: () => {
      const v = view.current;
      const open = bars_.current.find || bars_.current.goto;
      if (v && bars_.current.find) closeSearchPanel(v);
      setBars((b) => ({ ...b, find: false, goto: false }));
      return open;
    },
    reportHunks: () => {
      const v = view.current;
      const count = merge.current ? merge.current.chunks.length : v ? hunkCount(v.state) : 0;
      if (count === tracker.current.hunks) return;
      tracker.current.hunks = count;
      handlers.current.onHunksChange?.(count);
    },
  });
  const bars_ = useRef(bars);
  bars_.current = bars;
  const handlers = useRef<Handlers & { onHunksChange: ((count: number) => void) | undefined }>({
    onModifiedChange,
    onUserEdit,
    onSave,
    onViewChange,
    onGoToDefinition,
    onModEnter,
    onHunksChange,
    ...ui.current,
  });
  handlers.current = { onModifiedChange, onUserEdit, onSave, onViewChange, onGoToDefinition, onModEnter, onHunksChange, ...ui.current };
  const start = useRef({ text, snapshot, caret, scrollTop, preserveCarriageReturns, readOnly, ariaLabel });
  const name = useRef(fileName);
  const latestSql = useRef(sql);
  latestSql.current = sql;
  const latestVariables = useRef(variables);
  latestVariables.current = variables;
  const latestDiff = useRef(diff);
  latestDiff.current = diff;
  const latestReadOnly = useRef(readOnly);
  latestReadOnly.current = readOnly;
  // Side by side is a pair of editors, so entering or leaving it (or a new baseline in it) builds the view again from the
  // buffer's text; the undo history does not carry over. Unified and the plain editor are one view that is only reconfigured.
  const structure = diff?.layout === "split" ? `split:${diff.revision}` : "single";
  const carry = useRef<Carried | null>(null);

  // `structure` is the only reason to build again: the view is made from the refs of the moment it changes.
  // biome-ignore lint/correctness/useExhaustiveDependencies: see above.
  useEffect(() => {
    const parent = host.current;
    if (!parent) return;
    const first = start.current;
    const carried = carry.current;
    carry.current = null;
    const split = latestDiff.current?.layout === "split" ? latestDiff.current : undefined;
    // The editor lives in a shadow root: CodeMirror adopts its stylesheets there instead of writing a <style> element,
    // which the page's CSP (style-src 'self') refuses. A rebuild reuses the root.
    const shadow = parent.shadowRoot ?? parent.attachShadow({ mode: "open" });
    shadow.replaceChildren();
    const mount = document.createElement("div");
    mount.style.height = "100%";
    shadow.append(mount);

    let state: EditorState;
    if (carried) {
      state = EditorState.create({
        doc: carried.text,
        selection: { anchor: clamp(carried.caret, carried.text.length) },
        extensions: baseExtensions(first.preserveCarriageReturns),
      });
    } else if (first.snapshot?.state) {
      state = first.snapshot.state as EditorState;
      baseline.current = first.snapshot.baseline as Text;
    } else {
      state = EditorState.create({
        doc: first.text,
        selection: { anchor: clamp(first.caret, first.text.length) },
        extensions: baseExtensions(first.preserveCarriageReturns),
      });
      baseline.current = state.doc;
    }
    let mounted: Mounted;
    if (split) {
      // The column of hunk controls sits between the two editors, outside their theme: it gets its width from the root.
      if (split.reviewable && !shadow.adoptedStyleSheets.includes(revertColumn)) shadow.adoptedStyleSheets = [...shadow.adoptedStyleSheets, revertColumn];
      const pair = new MergeView({
        a: { doc: split.baseline, extensions: baselineSideExtensions(first.preserveCarriageReturns) },
        b: { doc: state.doc.toString(), selection: state.selection, extensions: baseExtensions(first.preserveCarriageReturns) },
        parent: mount,
        root: shadow,
        orientation: "a-b",
        ...(split.reviewable
          ? {
              revertControls: "a-to-b" as const,
              renderRevertControl: splitControls(
                () => merge.current,
                () => handlers.current.reportHunks(),
              ),
            }
          : {}),
        highlightChanges: true,
        gutter: true,
        collapseUnchanged: { margin: 3, minSize: 6 },
        diffConfig: { scanLimit: 500, timeout: split.timeoutMs },
      });
      merge.current = pair;
      mounted = { view: pair.b, merge: pair, destroy: () => pair.destroy() };
    } else {
      const editor = new EditorView({ state, parent: mount, root: shadow });
      mounted = { view: editor, merge: null, destroy: () => editor.destroy() };
    }
    const editor = mounted.view;
    view.current = editor;
    tracker.current.modified = !editor.state.doc.eq(baseline.current);
    // A search left open in a restored state still shows its bar.
    if (searchPanelOpen(editor.state)) setBars((b) => ({ ...b, find: true }));
    editor.dispatch({
      effects: [
        handlerSlot.reconfigure(dynamicExtensions(() => handlers.current, baseline, tracker.current, first.ariaLabel)),
        readOnlySlot.reconfigure([EditorState.readOnly.of(latestReadOnly.current), EditorView.editable.of(!latestReadOnly.current)]),
        templateSlot.reconfigure(templateExtensions(() => latestVariables.current)),
        // The SQL keys and the statement mark read the owner's current props, so a restored snapshot never calls the previous owner's closures.
        sqlRuntimeSlot.reconfigure(latestSql.current ? sqlExtensions(() => latestSql.current as SqlEditorProps) : []),
        sqlLanguageSlot.reconfigure(latestSql.current ? sqlLanguage(latestSql.current) : []),
      ],
    });
    const top = carried?.scrollTop ?? first.snapshot?.scrollTop ?? first.scrollTop;
    if (top > 0) {
      requestAnimationFrame(() => {
        editor.scrollDOM.scrollTop = top;
      });
    }
    let alive = true;
    // A SQL editor has its own language, with the schema; the generic pack would be a second one.
    void (latestSql.current ? Promise.resolve(null) : loadLanguage(name.current)).then((support) => {
      if (!alive || !support) return;
      editor.dispatch({ effects: languageSlot.reconfigure(support) });
      mounted.merge?.a.dispatch({ effects: StateEffect.appendConfig.of(support) });
    });
    handlers.current.reportHunks();
    return () => {
      alive = false;
      carry.current = { text: editor.state.doc.toString(), caret: editor.state.selection.main.head, scrollTop: editor.scrollDOM.scrollTop };
      mounted.destroy();
      view.current = null;
      merge.current = null;
    };
  }, [structure]);

  // The unified diff is an extension of the one view: it comes and goes with the prop, and starts again from a new baseline.
  // A new schema or dialect (the catalog arrived, another connection was chosen) changes the language only; the view and the history stay.
  const sqlDialect = sql?.dialect;
  const sqlSchema = sql?.schema;
  const sqlDefault = sql?.defaultSchema;
  // biome-ignore lint/correctness/useExhaustiveDependencies: the three values are what the language is built from; the props are read through the ref.
  useEffect(() => {
    const current = latestSql.current;
    view.current?.dispatch({ effects: sqlLanguageSlot.reconfigure(current ? sqlLanguage(current) : []) });
  }, [sqlDialect, sqlSchema, sqlDefault]);

  const wanted = diff && diff.layout === "unified" ? diff.revision : "";
  // biome-ignore lint/correctness/useExhaustiveDependencies: `structure` rebuilds the view, which then needs this check again.
  useEffect(() => {
    const v = view.current;
    if (!v || merge.current) return;
    if (v.state.facet(diffKey) !== wanted) {
      const current = latestDiff.current;
      v.dispatch({ effects: diffSlot.reconfigure(current && current.layout === "unified" ? unifiedDiff(current, v.state) : []) });
    }
    handlers.current.reportHunks();
  }, [wanted, structure]);

  // The owner described its variables again (another environment): the references are drawn again.
  useEffect(() => {
    if (variables) view.current?.dispatch({ effects: refreshTemplate.of(null) });
  }, [variables]);

  useEffect(() => {
    view.current?.dispatch({ effects: readOnlySlot.reconfigure([EditorState.readOnly.of(readOnly), EditorView.editable.of(!readOnly)]) });
  }, [readOnly]);

  useImperativeHandle(
    ref,
    (): CodeEditorHandle => ({
      text: () => view.current?.state.doc.toString() ?? "",
      isModified: () => (view.current ? !view.current.state.doc.eq(baseline.current) : false),
      markSaved(saved) {
        const v = view.current;
        if (!v) return false;
        baseline.current = v.state.toText(saved);
        const modified = !v.state.doc.eq(baseline.current);
        tracker.current.modified = modified;
        handlers.current.onModifiedChange?.(modified);
        return modified;
      },
      replaceText(next, asSaved) {
        const v = view.current;
        if (!v) return;
        const change = minimalChange(v.state.doc.toString(), next);
        if (change) v.dispatch({ changes: change, annotations: [Transaction.addToHistory.of(false), Transaction.remote.of(true)] });
        if (asSaved) {
          baseline.current = v.state.doc;
          tracker.current.modified = false;
          handlers.current.onModifiedChange?.(false);
        }
      },
      applyText(next) {
        const v = view.current;
        if (!v) return;
        const change = minimalChange(v.state.doc.toString(), next);
        if (change) v.dispatch({ changes: change, userEvent: "input.paste" });
        // Typing, as far as the owner is concerned: the editor's own update listener reports whether it differs from the saved text.
      },
      snapshot(): CodeEditorSnapshot {
        const v = view.current;
        if (!v) return { state: undefined, baseline: baseline.current, caret: 0, scrollTop: 0 };
        // The right-hand editor of a side-by-side diff carries the merge view's machinery: keep the buffer in a plain state.
        const state = merge.current
          ? EditorState.create({ doc: v.state.doc, selection: v.state.selection, extensions: baseExtensions(start.current.preserveCarriageReturns) })
          : v.state;
        return { state, baseline: baseline.current, caret: v.state.selection.main.head, scrollTop: v.scrollDOM.scrollTop };
      },
      ...sqlHandle(() => view.current),
      focus: () => view.current?.focus(),
      goTo: (line, column) => {
        if (view.current) goToLine(view.current, line, column);
      },
      acceptAll() {
        if (merge.current) acceptAllSplit(merge.current);
        else if (view.current) acceptAllUnified(view.current);
        handlers.current.reportHunks();
      },
      rejectAll() {
        if (merge.current) rejectAllSplit(merge.current);
        else if (view.current) rejectAllUnified(view.current);
        handlers.current.reportHunks();
      },
    }),
    [],
  );

  const v = view.current;
  return (
    <div data-part="code-editor" className={cn("flex min-h-0 min-w-0 flex-1 flex-col", className)}>
      {v && bars.find ? (
        <FindBar view={v} showReplace={bars.replace} focusToken={bars.focus} onShowReplace={(show) => setBars((b) => ({ ...b, replace: show }))} />
      ) : null}
      {v && bars.goto ? <GoToBar view={v} focusToken={bars.focus} onClose={() => setBars((b) => ({ ...b, goto: false }))} /> : null}
      <div ref={host} className="min-h-0 min-w-0 flex-1 overflow-hidden" />
    </div>
  );
}
