// Folds a TranscriptItem answer's full content into the item's display view,
// so a truncated tool output or diff expands to its full redacted text. The
// content is the host's JSON of the stored item; its fields depend on the kind.

import type { TranscriptViewVM } from "./types";

interface StoredContent {
  Text?: string;
  Title?: string;
  Input?: string;
  Output?: string;
  Path?: string;
  OldPath?: string;
  Diff?: string;
  Steps?: string[];
}

const expandTabs = (value: string): string => value.replaceAll("\t", "    ");

export function expandView(kind: string, content: unknown, base: TranscriptViewVM): TranscriptViewVM {
  if (typeof content !== "object" || content === null) return base;
  const stored = content as StoredContent;
  const withText = (text: string | undefined): TranscriptViewVM => (text ? { ...base, text: expandTabs(text), truncated: false } : base);
  switch (kind) {
    case "tool_call": {
      const view = withText(stored.Output);
      return { ...view, title: stored.Title ? expandTabs(stored.Title) : view.title, input: stored.Input ? expandTabs(stored.Input) : view.input };
    }
    case "file_change": {
      const view = withText(stored.Diff);
      return { ...view, title: stored.Path ? expandTabs(stored.Path) : view.title, input: stored.OldPath ? expandTabs(stored.OldPath) : view.input };
    }
    case "plan": {
      if (!stored.Steps || stored.Steps.length === 0) return base;
      const steps = stored.Steps.map(expandTabs);
      return { ...base, steps, text: steps.join("\n"), truncated: false };
    }
    default:
      return withText(stored.Text);
  }
}
