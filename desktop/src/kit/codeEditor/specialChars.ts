// The characters the one-line filter input marks, beyond CodeMirror's own list: the zero-width characters, the bidi marks, embeddings, overrides and
// isolates, the word joiner and the byte order mark. They are the ones visibleText makes visible in a cell, so a filter cannot hide what a value
// could not: a pasted condition shows an override as plainly as a result shows one.
export const LINE_SPECIAL_CHARS = /[\u200b-\u200f\u202a-\u202e\u2060\u2066-\u2069\ufeff]/;
