import { closeSearchPanel, findNext, findPrevious, getSearchQuery, replaceAll, replaceNext, SearchQuery, setSearchQuery } from "@codemirror/search";
import { EditorView } from "@codemirror/view";
import { ArrowDown, ArrowUp, ChevronRight, X } from "lucide-react";
import { type KeyboardEvent, useEffect, useRef, useState } from "react";
import { Button } from "../Button";
import { cn } from "../cn";
import { IconButton } from "../IconButton";
import { InputGroup, InputGroupAddon, InputGroupInput } from "../input-group";
import { Toggle } from "../toggle";
import { parseGoTo } from "./gotoLine";

// The find bar and the go-to-line box are React, built from the kit's own controls. They sit above the editor, in the page, not
// inside CodeMirror's DOM: the editor lives in a shadow root (so its styles are adopted, which the page's CSP allows), and the
// page's utility classes do not reach into it.

const MAX_COUNTED = 1000;

function matchCount(view: EditorView, query: SearchQuery): { readonly total: number; readonly current: number; readonly capped: boolean } {
  if (!query.valid || query.search === "") return { total: 0, current: 0, capped: false };
  const sel = view.state.selection.main;
  let total = 0;
  let current = 0;
  const cursor = query.getCursor(view.state);
  for (let r = cursor.next(); !r.done; r = cursor.next()) {
    total++;
    if (r.value.from === sel.from && r.value.to === sel.to) current = total;
    if (total >= MAX_COUNTED) return { total, current, capped: true };
  }
  return { total, current, capped: false };
}

function matchLabel(search: string, counts: { readonly total: number; readonly current: number; readonly capped: boolean }): string {
  if (search === "") return "";
  if (counts.total === 0) return "No results";
  const total = `${counts.total}${counts.capped ? "+" : ""}`;
  if (counts.current > 0) return `${counts.current} of ${total}`;
  return `${total} ${counts.total === 1 ? "result" : "results"}`;
}

export function FindBar({
  view,
  showReplace,
  focusToken,
  onShowReplace,
}: {
  readonly view: EditorView;
  readonly showReplace: boolean;
  /** Changes when the find shortcut is pressed again: the field takes focus. */
  readonly focusToken: number;
  readonly onShowReplace: (show: boolean) => void;
}) {
  const initial = getSearchQuery(view.state);
  const [find, setFind] = useState(initial.search);
  const [replace, setReplace] = useState(initial.replace);
  const [caseSensitive, setCase] = useState(initial.caseSensitive);
  const [wholeWord, setWord] = useState(initial.wholeWord);
  const [regexp, setRegexp] = useState(initial.regexp);
  const replaceRef = useRef<HTMLInputElement>(null);
  const findRef = useRef<HTMLInputElement>(null);

  const push = (next: Partial<{ search: string; replace: string; caseSensitive: boolean; wholeWord: boolean; regexp: boolean }>) => {
    const query = new SearchQuery({ search: find, replace, caseSensitive, wholeWord, regexp, ...next });
    view.dispatch({ effects: setSearchQuery.of(query) });
  };
  // A new token is a request to focus: the replace field when the replace row is up, else the find field.
  // biome-ignore lint/correctness/useExhaustiveDependencies: focusToken is the trigger, not a value the effect reads
  useEffect(() => {
    const field = showReplace ? replaceRef.current : findRef.current;
    field?.focus();
    field?.select();
  }, [focusToken, showReplace]);

  const query = getSearchQuery(view.state);
  const counts = matchCount(view, query);
  const close = () => {
    closeSearchPanel(view);
    view.focus();
  };
  const keys = (event: KeyboardEvent, enter: () => void) => {
    // Keys typed here never reach the editor or the frame's shortcuts.
    event.stopPropagation();
    if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === "h") {
      event.preventDefault();
      onShowReplace(true);
    } else if (event.key === "Escape") close();
    else if (event.key === "Enter" && !event.nativeEvent.isComposing) {
      event.preventDefault();
      enter();
    }
  };

  return (
    <search data-part="find-bar" aria-label="Find and replace" className="flex flex-col gap-xs px-lg py-xs">
      <div className="flex items-center gap-xs">
        <IconButton
          size="xs"
          variant="ghost"
          label={showReplace ? "Hide replace" : "Show replace"}
          toggled={showReplace}
          onClick={() => onShowReplace(!showReplace)}
          icon={<ChevronRight className={cn("size-3.5 transition-transform", showReplace && "rotate-90")} strokeWidth={1.5} aria-hidden />}
        />
        <InputGroup className="h-7 w-72 shrink-0">
          <InputGroupInput
            ref={findRef}
            aria-label="Find"
            aria-invalid={query.search !== "" && !query.valid ? true : undefined}
            placeholder="Find"
            value={find}
            spellCheck={false}
            className="text-small"
            onChange={(e) => {
              setFind(e.target.value);
              push({ search: e.target.value });
            }}
            onKeyDown={(e) => keys(e, () => (e.shiftKey ? findPrevious(view) : findNext(view)))}
          />
          <InputGroupAddon align="inline-end" className="gap-0 pr-0.5">
            <Toggle
              size="sm"
              aria-label="Match case"
              title="Match case"
              pressed={caseSensitive}
              onPressedChange={(v) => {
                setCase(v);
                push({ caseSensitive: v });
              }}
              className="h-6 min-w-6 px-1 font-mono text-caption"
            >
              Aa
            </Toggle>
            <Toggle
              size="sm"
              aria-label="Whole word"
              title="Whole word"
              pressed={wholeWord}
              onPressedChange={(v) => {
                setWord(v);
                push({ wholeWord: v });
              }}
              className="h-6 min-w-6 px-1 font-mono text-caption"
            >
              ab
            </Toggle>
            <Toggle
              size="sm"
              aria-label="Regular expression"
              title="Regular expression"
              pressed={regexp}
              onPressedChange={(v) => {
                setRegexp(v);
                push({ regexp: v });
              }}
              className="h-6 min-w-6 px-1 font-mono text-caption"
            >
              .*
            </Toggle>
          </InputGroupAddon>
        </InputGroup>
        <span data-part="find-count" role="status" className="kit-tabular min-w-[5.5rem] text-caption text-fg-muted">
          {matchLabel(query.search, counts)}
        </span>
        <IconButton
          size="xs"
          variant="ghost"
          label="Previous match"
          icon={<ArrowUp className="size-3.5" strokeWidth={1.5} aria-hidden />}
          onClick={() => findPrevious(view)}
        />
        <IconButton
          size="xs"
          variant="ghost"
          label="Next match"
          icon={<ArrowDown className="size-3.5" strokeWidth={1.5} aria-hidden />}
          onClick={() => findNext(view)}
        />
        <IconButton
          size="xs"
          variant="ghost"
          label="Close find"
          className="ms-auto"
          icon={<X className="size-3.5" strokeWidth={1.5} aria-hidden />}
          onClick={close}
        />
      </div>
      {showReplace ? (
        <div className="flex items-center gap-xs ps-7">
          <InputGroup className="h-7 w-72 shrink-0">
            <InputGroupInput
              ref={replaceRef}
              aria-label="Replace"
              placeholder="Replace"
              value={replace}
              spellCheck={false}
              className="text-small"
              onChange={(e) => {
                setReplace(e.target.value);
                push({ replace: e.target.value });
              }}
              onKeyDown={(e) => keys(e, () => replaceNext(view))}
            />
          </InputGroup>
          <Button size="xs" variant="secondary" onClick={() => replaceNext(view)}>
            Replace
          </Button>
          <Button size="xs" variant="secondary" onClick={() => replaceAll(view)}>
            Replace all
          </Button>
        </div>
      ) : null}
    </search>
  );
}

export function GoToBar({ view, focusToken, onClose }: { readonly view: EditorView; readonly focusToken: number; readonly onClose: () => void }) {
  const input = useRef<HTMLInputElement>(null);
  // biome-ignore lint/correctness/useExhaustiveDependencies: focusToken is the trigger, not a value the effect reads
  useEffect(() => input.current?.focus(), [focusToken]);
  const [value, setValue] = useState("");
  const total = view.state.doc.lines;
  const parsed = parseGoTo(value);
  const close = () => {
    onClose();
    view.focus();
  };
  const submit = () => {
    if (!parsed) return;
    goToLine(view, parsed.line, parsed.column);
    close();
  };
  return (
    <search data-part="goto-bar" aria-label="Go to line" className="flex items-center gap-xs px-lg py-xs">
      <InputGroup className="h-7 w-64 shrink-0">
        <InputGroupInput
          aria-label="Go to line"
          aria-invalid={value !== "" && !parsed ? true : undefined}
          placeholder={`Line or line:column (1–${total})`}
          ref={input}
          value={value}
          spellCheck={false}
          className="text-small"
          onChange={(e) => setValue(e.target.value)}
          onKeyDown={(e) => {
            e.stopPropagation();
            if (e.key === "Escape") close();
            else if (e.key === "Enter" && !e.nativeEvent.isComposing) {
              e.preventDefault();
              submit();
            }
          }}
        />
      </InputGroup>
      <Button size="xs" variant="secondary" disabled={!parsed} onClick={submit}>
        Go
      </Button>
      <IconButton
        size="xs"
        variant="ghost"
        label="Close go to line"
        className="ms-auto"
        icon={<X className="size-3.5" strokeWidth={1.5} aria-hidden />}
        onClick={close}
      />
    </search>
  );
}

/** Moves the caret to a 1-based line and optional column, clamped to the document, and scrolls it to the middle. */
export function goToLine(view: EditorView, line: number, column?: number): void {
  const info = view.state.doc.line(Math.min(Math.max(line, 1), view.state.doc.lines));
  const pos = Math.min(info.from + Math.max((column ?? 1) - 1, 0), info.to);
  view.dispatch({ selection: { anchor: pos }, effects: EditorView.scrollIntoView(pos, { y: "center" }) });
}
