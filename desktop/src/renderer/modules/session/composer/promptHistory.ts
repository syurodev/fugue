// ↑ and ↓ in an empty prompt walk the session's earlier prompts (desktop-app §5.7). The keys are
// taken only while the box is empty or still holds exactly the prompt that was recalled, so an
// open suggestion list or a half-typed IME composition keeps them.

export interface HistoryState {
  /** Index into the prompts, newest last; -1 when nothing is recalled. */
  readonly index: number;
  /** The text that recall put in the box. */
  readonly recalled: string;
}

export const NO_HISTORY: HistoryState = { index: -1, recalled: "" };

export interface HistoryStep {
  readonly state: HistoryState;
  /** The new box text, or undefined when the key is not ours. */
  readonly text: string | undefined;
}

export function stepHistory(prompts: readonly string[], state: HistoryState, key: "ArrowUp" | "ArrowDown", current: string, composing: boolean): HistoryStep {
  const untouched = { state, text: undefined };
  if (composing || prompts.length === 0) return untouched;
  const owns = current === "" || (state.index >= 0 && current === state.recalled);
  if (!owns) return untouched;
  if (key === "ArrowUp") {
    const index = state.index < 0 ? prompts.length - 1 : Math.max(0, state.index - 1);
    const text = prompts[index] ?? "";
    return { state: { index, recalled: text }, text };
  }
  if (state.index < 0) return untouched;
  if (state.index >= prompts.length - 1) return { state: NO_HISTORY, text: "" };
  const index = state.index + 1;
  const text = prompts[index] ?? "";
  return { state: { index, recalled: text }, text };
}
