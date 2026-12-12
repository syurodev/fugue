import { HighlightStyle } from "@codemirror/language";
import { EditorView } from "@codemirror/view";
import { tags as t } from "@lezer/highlight";

// Every colour is a token of the theme (`--syntax-*`, `--fg`, the washes), so light and dark switch with the page and
// nothing here names a colour. The viewer's highlighter and this one read the same tokens.

export const editorTheme = EditorView.theme({
  "&": { color: "var(--fg)", backgroundColor: "var(--canvas-bg)", height: "100%", fontSize: "var(--text-code-small)" },
  "&.cm-focused": { outline: "none" },
  ".cm-scroller": { fontFamily: "var(--font-mono)", lineHeight: "var(--text-code-small--line-height)", overflow: "auto" },
  ".cm-content": { caretColor: "var(--fg)", padding: "var(--space-sm) 0" },
  ".cm-cursor, .cm-dropCursor": { borderLeftColor: "var(--fg)" },
  ".cm-gutters": { backgroundColor: "var(--canvas-bg)", color: "var(--fg-subtle)", border: "none" },
  ".cm-lineNumbers .cm-gutterElement": { padding: "0 var(--space-md) 0 var(--space-lg)", minWidth: "3.5ch" },
  ".cm-activeLine": { backgroundColor: "var(--hover-wash)" },
  ".cm-activeLineGutter": { backgroundColor: "var(--hover-wash)", color: "var(--fg)" },
  "&.cm-focused > .cm-scroller > .cm-selectionLayer .cm-selectionBackground, .cm-selectionBackground, .cm-content ::selection": {
    backgroundColor: "var(--selected-focus-wash)",
  },
  ".cm-matchingBracket, .cm-nonmatchingBracket": { backgroundColor: "var(--selected-wash)", outline: "1px solid var(--line-rest)" },
  ".cm-nonmatchingBracket": { color: "var(--syntax-invalid)" },
  ".cm-specialChar": { color: "var(--syntax-invalid)" },
  ".cm-searchMatch": { backgroundColor: "var(--tone-yellow-bg)", outline: "1px solid var(--line-rest)" },
  ".cm-searchMatch.cm-searchMatch-selected": { backgroundColor: "var(--tone-orange-bg)" },
  ".cm-selectionMatch": { backgroundColor: "var(--fill-soft-hover)" },
  ".cm-panels": { display: "none" },
  ".cm-placeholder": { color: "var(--placeholder)" },
  // @codemirror/merge
  ".cm-changedLine, .cm-insertedLine": { backgroundColor: "var(--tone-green-bg)" },
  ".cm-deletedLine, .cm-deletedChunk": { backgroundColor: "var(--tone-red-bg)" },
  ".cm-changedText": { backgroundColor: "var(--tone-green-bg)", textDecoration: "underline", textDecorationColor: "var(--palette-green)" },
  ".cm-deletedChunk .cm-deletedText": { backgroundColor: "var(--tone-red-bg)", textDecoration: "line-through", textDecorationColor: "var(--palette-red)" },
  ".cm-changeGutter": { width: "var(--space-xs)" },
  ".cm-changedLineGutter": { backgroundColor: "var(--palette-green)" },
  ".cm-deletedLineGutter": { backgroundColor: "var(--palette-red)" },
  ".cm-collapsedLines": { color: "var(--fg-muted)", background: "var(--fill-soft)", cursor: "pointer", fontFamily: "var(--font-sans)" },
  ".cm-merge-revert button": { color: "var(--fg)", cursor: "pointer", border: "none", background: "transparent" },
  // The hunk decisions of File | Diff (FUG-266): Accept and Reject beside a hunk, in the unified view (above the deleted text)
  // and the side-by-side view (in the column between the two texts).
  // `@codemirror/merge` paints its own buttons in fixed colours; these outrank that with the theme's tokens.
  ".cm-deletedChunk .cm-chunkButtons button.cm-hunk-button": {
    fontFamily: "var(--font-sans)",
    fontSize: "var(--text-caption)",
    lineHeight: "var(--text-caption--line-height)",
    color: "var(--fg)",
    background: "var(--surface-base)",
    border: "1px solid var(--line-rest)",
    borderRadius: "var(--radius-sm)",
    padding: "0 var(--space-sm)",
    cursor: "pointer",
  },
  ".cm-deletedChunk .cm-chunkButtons button.cm-hunk-button:hover": { background: "var(--hover-wash)" },
  ".cm-deletedChunk .cm-chunkButtons button.cm-hunk-accept": { color: "var(--tone-success-fg)" },
  ".cm-deletedChunk .cm-chunkButtons button.cm-hunk-reject": { color: "var(--tone-danger-fg)" },
  ".cm-deletedChunk .cm-chunkButtons": { display: "flex", gap: "var(--space-xs)", padding: "var(--space-xs)", color: "var(--fg)" },
});

export const highlightStyle = HighlightStyle.define([
  { tag: [t.keyword, t.controlKeyword, t.operatorKeyword, t.definitionKeyword, t.moduleKeyword, t.modifier, t.self], color: "var(--syntax-keyword)" },
  { tag: [t.string, t.special(t.string), t.regexp, t.escape, t.character, t.attributeValue], color: "var(--syntax-string)" },
  { tag: [t.number, t.bool, t.null, t.atom, t.integer, t.float, t.unit, t.literal], color: "var(--syntax-number)" },
  { tag: [t.typeName, t.className, t.namespace, t.tagName, t.standard(t.typeName)], color: "var(--syntax-type)" },
  {
    tag: [t.function(t.variableName), t.function(t.propertyName), t.definition(t.function(t.variableName)), t.heading, t.macroName],
    color: "var(--syntax-function)",
  },
  { tag: [t.variableName, t.propertyName, t.definition(t.variableName), t.attributeName, t.labelName, t.name], color: "var(--syntax-variable)" },
  {
    tag: [t.operator, t.punctuation, t.separator, t.bracket, t.angleBracket, t.squareBracket, t.paren, t.brace, t.derefOperator, t.compareOperator],
    color: "var(--syntax-operator)",
  },
  { tag: [t.comment, t.lineComment, t.blockComment, t.docComment], color: "var(--syntax-comment)", fontStyle: "italic" },
  { tag: [t.meta, t.processingInstruction, t.documentMeta, t.annotation, t.contentSeparator], color: "var(--syntax-meta)" },
  { tag: [t.link, t.url], color: "var(--link)", textDecoration: "underline" },
  { tag: t.emphasis, fontStyle: "italic" },
  { tag: t.strong, fontWeight: "bold" },
  { tag: t.strikethrough, textDecoration: "line-through" },
  { tag: t.invalid, color: "var(--syntax-invalid)" },
]);
