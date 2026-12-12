import { closeBrackets, closeBracketsKeymap } from "@codemirror/autocomplete";
import { defaultKeymap, history, historyKeymap } from "@codemirror/commands";
import { bracketMatching, indentOnInput, syntaxHighlighting } from "@codemirror/language";
import { closeSearchPanel, findNext, findPrevious, highlightSelectionMatches, openSearchPanel, search, searchPanelOpen } from "@codemirror/search";
import { Compartment, EditorState, type Extension, Text, Transaction } from "@codemirror/state";
import { drawSelection, EditorView, highlightActiveLine, highlightActiveLineGutter, highlightSpecialChars, keymap, lineNumbers } from "@codemirror/view";
import { useEffect, useImperativeHandle, useRef, useState } from "react";
import { cn } from "../cn";
import { FindBar, GoToBar, goToLine } from "./bars";
import { loadLanguage } from "./languages";
import { minimalChange } from "./textDiff";
import { editorTheme, highlightStyle } from "./theme";
import type { CodeEditorHandle, CodeEditorProps, CodeEditorSnapshot } from "./types";

// One compartment each for what changes while an editor lives: the language (loaded on demand), read-only, and the
// handlers of the current owner (a snapshot restored into a new view must not call the previous owner's closures).
const languageSlot = new Compartment();
const readOnlySlot = new Compartment();
const handlerSlot = new Compartment();

const clamp = (n: number, max: number): number => Math.min(Math.max(Number.isFinite(n) ? n : 0, 0), max);

interface Handlers {
  onModifiedChange: ((modified: boolean) => void) | undefined;
  onUserEdit: (() => void) | undefined;
  onSave: (() => void) | undefined;
  onViewChange: (() => void) | undefined;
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
    readOnlySlot.of([]),
    handlerSlot.of([]),
  ];
}

/** The keys: CodeMirror's defaults and history, plus the ones of this editor. No vim and no other keymap pack (FE-16). */
function ownKeymap(handlers: () => Handlers): Extension {
  return keymap.of([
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
    EditorView.domEventHandlers({ scroll: () => void handlers().onViewChange?.() }),
    EditorView.updateListener.of((update) => {
      if (update.selectionSet) handlers().onViewChange?.();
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
  ref,
  className,
  "aria-label": ariaLabel,
}: CodeEditorProps) {
  const host = useRef<HTMLDivElement>(null);
  const view = useRef<EditorView | null>(null);
  const baseline = useRef<Text>(Text.empty);
  const [bars, setBars] = useState({ find: false, replace: false, goto: false, focus: 0 });
  const [, refresh] = useState(0);
  const tracker = useRef({ modified: false });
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
  });
  const bars_ = useRef(bars);
  bars_.current = bars;
  const handlers = useRef<Handlers>({ onModifiedChange, onUserEdit, onSave, onViewChange, ...ui.current });
  handlers.current = { onModifiedChange, onUserEdit, onSave, onViewChange, ...ui.current };
  const start = useRef({ text, snapshot, caret, scrollTop, preserveCarriageReturns, readOnly, ariaLabel });
  const name = useRef(fileName);

  useEffect(() => {
    const parent = host.current;
    if (!parent) return;
    const first = start.current;
    let state: EditorState;
    if (first.snapshot) {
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
    // The editor lives in a shadow root: CodeMirror adopts its stylesheets there instead of writing a <style> element,
    // which the page's CSP (style-src 'self') refuses.
    const shadow = parent.attachShadow({ mode: "open" });
    const mount = document.createElement("div");
    mount.style.height = "100%";
    shadow.append(mount);
    const editor = new EditorView({ state, parent: mount, root: shadow });
    view.current = editor;
    tracker.current.modified = !state.doc.eq(baseline.current);
    // A search left open in a restored state still shows its bar.
    if (searchPanelOpen(editor.state)) setBars((b) => ({ ...b, find: true }));
    editor.dispatch({
      effects: [
        handlerSlot.reconfigure(dynamicExtensions(() => handlers.current, baseline, tracker.current, first.ariaLabel)),
        readOnlySlot.reconfigure([EditorState.readOnly.of(first.readOnly), EditorView.editable.of(!first.readOnly)]),
      ],
    });
    const top = first.snapshot?.scrollTop ?? first.scrollTop;
    if (top > 0) {
      requestAnimationFrame(() => {
        editor.scrollDOM.scrollTop = top;
      });
    }
    let alive = true;
    void loadLanguage(name.current).then((support) => {
      if (alive && support) editor.dispatch({ effects: languageSlot.reconfigure(support) });
    });
    return () => {
      alive = false;
      editor.destroy();
      view.current = null;
    };
  }, []);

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
        return { state: v.state, baseline: baseline.current, caret: v.state.selection.main.head, scrollTop: v.scrollDOM.scrollTop };
      },
      focus: () => view.current?.focus(),
      goTo: (line, column) => {
        if (view.current) goToLine(view.current, line, column);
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
