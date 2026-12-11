// The renderer's shared markdown: the one view for transcript text (trusted) and for text another party wrote
// (untrusted, such as a memory entry), the code highlighter it uses, and the small pieces other modules reuse.
// Modules import it only through this file.

export { FileBadge, type FileBadgeProps } from "./FileBadge";
export { useHighlight } from "./highlight/highlightClient";
export { grammarFor } from "./highlight/languages";
export { MarkdownEditor, type MarkdownEditorProps } from "./MarkdownEditor";
export { MarkdownView, type MarkdownViewProps } from "./MarkdownView";
export { MentionedText } from "./MentionedText";
export { untab } from "./text";
export { type FileActionsApi, useFileActions } from "./useFileActions";
