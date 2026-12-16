import { autocompletion, type CompletionContext, closeBrackets, closeBracketsKeymap, completionStatus } from "@codemirror/autocomplete";
import { defaultKeymap, history, historyKeymap } from "@codemirror/commands";
import { bracketMatching, syntaxHighlighting } from "@codemirror/language";
import { Compartment, EditorState } from "@codemirror/state";
import { EditorView, highlightSpecialChars, keymap, placeholder } from "@codemirror/view";
import { useEffect, useRef } from "react";
import { cn } from "../cn";
import { loadLanguage } from "./languages";
import { LINE_SPECIAL_CHARS } from "./specialChars";
import { modEnterKeymap, refreshTemplate, templateExtensions } from "./templateVariables";
import { highlightStyle } from "./theme";
import type { CodeLineProps, CodeLineSuggestion } from "./types";

const languageSlot = new Compartment();
const suggestionSlot = new Compartment();

// Every colour is a token of the theme, so light and dark follow the page.
const lineTheme = EditorView.theme({
  "&": { color: "var(--fg)", backgroundColor: "transparent", fontSize: "var(--text-code-small)", width: "100%", minWidth: "0" },
  "&.cm-focused": { outline: "none" },
  ".cm-scroller": { fontFamily: "var(--font-mono)", lineHeight: "var(--text-code-small--line-height)", overflow: "hidden", minWidth: "0" },
  ".cm-content": { caretColor: "var(--fg)", padding: "var(--space-xs) 0" },
  ".cm-line": { padding: "0" },
  ".cm-cursor": { borderLeftColor: "var(--fg)" },
  ".cm-specialChar": { color: "var(--syntax-invalid)" },
  ".cm-placeholder": { color: "var(--placeholder)" },
  ".cm-matchingBracket, .cm-nonmatchingBracket": { backgroundColor: "var(--selected-wash)" },
  "&.cm-focused > .cm-scroller > .cm-selectionLayer .cm-selectionBackground, .cm-selectionBackground, .cm-content ::selection": {
    backgroundColor: "var(--selected-focus-wash)",
  },
  ".cm-tooltip": { backgroundColor: "var(--surface-raised)", border: "1px solid var(--border-subtle)", borderRadius: "var(--radius-md)", color: "var(--fg)" },
  ".cm-tooltip-autocomplete > ul": { fontFamily: "var(--font-mono)", fontSize: "var(--text-code-small)", maxHeight: "16rem" },
  ".cm-tooltip-autocomplete > ul > li": { padding: "var(--space-xs) var(--space-sm)" },
  ".cm-tooltip-autocomplete > ul > li[aria-selected]": { backgroundColor: "var(--selected-wash)", color: "var(--fg)" },
  ".cm-completionDetail": { color: "var(--fg-subtle)", marginLeft: "var(--space-sm)", fontStyle: "normal" },
});

function completionSource(list: readonly CodeLineSuggestion[]) {
  const options = list.map((s) => ({ label: s.label, apply: s.apply, ...(s.detail ? { detail: s.detail } : {}), type: "property" }));
  return (ctx: CompletionContext) => {
    const word = ctx.matchBefore(/[\p{L}\p{N}_$]*/u);
    if (!word || (word.from === word.to && !ctx.explicit)) return null;
    return { from: word.from, options, validFor: /^[\p{L}\p{N}_$]*$/u };
  };
}

export default function CodeLineImpl(props: CodeLineProps) {
  const host = useRef<HTMLDivElement>(null);
  const view = useRef<EditorView | null>(null);
  // The handlers of the current owner, read when a key or an edit comes, so the view is built once.
  const live = useRef(props);
  live.current = props;

  // biome-ignore lint/correctness/useExhaustiveDependencies: the view is built once; what changes goes through `live` and the compartments
  useEffect(() => {
    if (!host.current) return;
    // In a shadow root, as the file editor is: CodeMirror then adopts its stylesheets there instead of writing a <style> element, which the
    // page's content security policy refuses.
    const shadow = host.current.shadowRoot ?? host.current.attachShadow({ mode: "open" });
    shadow.replaceChildren();
    const mount = document.createElement("div");
    mount.style.width = "100%";
    mount.style.minWidth = "0";
    shadow.append(mount);
    const v = new EditorView({
      parent: mount,
      root: shadow,
      state: EditorState.create({
        doc: props.value.replace(/\s*\n\s*/g, " "),
        extensions: [
          history(),
          highlightSpecialChars({ addSpecialChars: LINE_SPECIAL_CHARS }),
          closeBrackets(),
          bracketMatching(),
          syntaxHighlighting(highlightStyle),
          lineTheme,
          placeholder(props.placeholder ?? ""),
          EditorView.contentAttributes.of({ "aria-label": props["aria-label"], "aria-multiline": "false", spellcheck: "false" }),
          languageSlot.of([]),
          templateExtensions(() => live.current.variables),
          modEnterKeymap(() => live.current.onModEnter?.()),
          suggestionSlot.of(autocompletion({ override: [completionSource(props.suggestions)], icons: false })),
          // One line: a break typed or pasted becomes a space.
          EditorState.transactionFilter.of((tr) => (tr.newDoc.lines > 1 ? [] : tr)),
          EditorView.domEventHandlers({
            paste: (event, editor) => {
              const text = event.clipboardData?.getData("text/plain") ?? "";
              if (!/[\r\n]/.test(text)) return false;
              event.preventDefault();
              editor.dispatch(editor.state.replaceSelection(text.replace(/\s*[\r\n]+\s*/g, " ")));
              return true;
            },
          }),
          EditorView.updateListener.of((u) => {
            if (u.docChanged) live.current.onChange(u.state.doc.toString());
          }),
          keymap.of([
            {
              key: "Enter",
              run: (editor) => {
                // A chosen suggestion is accepted by the completion keymap first; Enter with the list closed submits.
                if (completionStatus(editor.state) === "active") return false;
                live.current.onSubmit(editor.state.doc.toString());
                return true;
              },
            },
            ...closeBracketsKeymap,
            ...defaultKeymap,
            ...historyKeymap,
          ]),
        ],
      }),
    });
    view.current = v;
    return () => {
      v.destroy();
      view.current = null;
    };
  }, []);

  useEffect(() => {
    if (props.variables) view.current?.dispatch({ effects: refreshTemplate.of(null) });
  }, [props.variables]);

  useEffect(() => {
    view.current?.dispatch({ effects: suggestionSlot.reconfigure(autocompletion({ override: [completionSource(props.suggestions)], icons: false })) });
  }, [props.suggestions]);

  // A value set from outside (a foreign key jump filled the bar) replaces the text; typing already matches it and changes nothing.
  useEffect(() => {
    const v = view.current;
    if (v && v.state.doc.toString() !== props.value)
      v.dispatch({ changes: { from: 0, to: v.state.doc.length, insert: props.value.replace(/\s*\n\s*/g, " ") } });
  }, [props.value]);

  useEffect(() => {
    let current = true;
    loadLanguage(props.languageFile ?? "filter.sql").then((support) => {
      if (current && support) view.current?.dispatch({ effects: languageSlot.reconfigure(support) });
    });
    return () => {
      current = false;
    };
  }, [props.languageFile]);

  return <div ref={host} data-part="code-line" aria-invalid={props.invalid || undefined} className={cn("min-w-0 flex-1 overflow-hidden", props.className)} />;
}
