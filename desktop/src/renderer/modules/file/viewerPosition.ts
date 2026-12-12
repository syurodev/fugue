// Where a go to definition is asked in the read-only viewer, which is not an editor: the position is read from the DOM
// (a click, or the selection the user left in the text) as a zero-based line and a character counted in UTF-16 code
// units, the way the language server counts.

import type { DefinitionAt } from "../../../kit";

const LINE = "[data-line]";
const CONTENT = '[data-slot="code-block-line-content"]';

interface CaretPositionDocument {
  caretPositionFromPoint?(x: number, y: number): { readonly offsetNode: Node; readonly offset: number } | null;
  caretRangeFromPoint?(x: number, y: number): Range | null;
}

function elementOf(node: Node): Element | null {
  return node instanceof Element ? node : node.parentElement;
}

/** The position of a caret (a text node and an offset in it) inside a viewer line, or null when it is outside every line. */
export function positionAtCaret(node: Node, offset: number): DefinitionAt | null {
  const line = elementOf(node)?.closest<HTMLElement>(LINE);
  const content = line?.querySelector(CONTENT);
  const number = Number(line?.dataset.line);
  if (!line || !content || !Number.isSafeInteger(number) || number < 1 || !content.contains(node)) return null;
  const range = document.createRange();
  range.setStart(content, 0);
  range.setEnd(node, offset);
  return { line: number - 1, character: range.toString().length };
}

/** The position under a point of the page, or null. */
export function positionAtPoint(x: number, y: number): DefinitionAt | null {
  const doc = document as unknown as CaretPositionDocument;
  const caret = doc.caretPositionFromPoint?.(x, y);
  if (caret) return positionAtCaret(caret.offsetNode, caret.offset);
  const range = doc.caretRangeFromPoint?.(x, y);
  return range ? positionAtCaret(range.startContainer, range.startOffset) : null;
}

/** The position of the selection the user left in the viewer (a click puts a collapsed one), or null when it is elsewhere. */
export function positionOfSelection(root: Element): DefinitionAt | null {
  const selection = document.getSelection();
  const focus = selection?.focusNode;
  if (!selection || !focus || !root.contains(focus)) return null;
  return positionAtCaret(focus, selection.focusOffset);
}
