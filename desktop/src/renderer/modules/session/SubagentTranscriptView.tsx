import { memo, useCallback, useMemo, useRef } from "react";
import { VirtualList } from "../../../kit";
import type { TranscriptItemVM } from "../../data";
import { LiveDots } from "./transcript/rows/LiveDots";
import { UserRow } from "./transcript/rows/MessageRows";
import { WorkGroup } from "./transcript/rows/WorkGroup";
import type { SubagentRun } from "./transcript/subagentSlotModel";
import { buildSubagentTranscriptRows, keepFollowingAfterEnd, type SubagentTranscriptRow } from "./transcript/subagentTranscriptModel";
import { TranscriptRowView } from "./transcript/TranscriptRowView";

const ESTIMATED_ROW_PX = 72;

const sameItems = (a: readonly TranscriptItemVM[], b: readonly TranscriptItemVM[]): boolean => a.length === b.length && a.every((item, i) => item === b[i]);

/** A work group, drawn again only when one of its items changed. */
const SubagentWorkRow = memo(
  function SubagentWorkRow({ groupKey, items }: { readonly groupKey: string; readonly items: readonly TranscriptItemVM[] }) {
    return <WorkGroup groupKey={groupKey} items={items} subagent />;
  },
  (prev, next) => prev.groupKey === next.groupKey && sameItems(prev.items, next.items),
);

function Row({ row }: { readonly row: SubagentTranscriptRow }) {
  switch (row.type) {
    case "model":
      return (
        <p data-part="subagent-model" className="m-0 text-small text-fg-muted">
          Model <span className="text-fg">{row.label}</span>
        </p>
      );
    case "live":
      return <LiveDots />;
    case "empty":
      return (
        <p data-part="subagent-empty" className="m-0 py-sm text-small text-fg-muted">
          {row.active ? "Waiting for the subagent's first message" : "No transcript steps recorded"}
        </p>
      );
    case "user":
      // The prompt is long more often than not: it is cut like a long message, with Show more.
      return <UserRow item={row.item} clamp />;
    case "work":
      return <SubagentWorkRow groupKey={row.key} items={row.items} />;
    default:
      return <TranscriptRowView row={row} />;
  }
}

/**
 * A subagent's Transcript view: the same rows as the main transcript (user bubble, work groups, messages)
 * built from the run's prompt and children, in a virtual list that follows the tail while the run works and
 * offers `Jump to latest` once the user scrolls up. Rows arriving never take focus, and the log is not announced.
 */
export function SubagentTranscriptView({ run }: { readonly run: SubagentRun }) {
  const active = run.phase === "running" || run.phase === "background";
  const { item, prompt, output, children } = run;
  const rows = useMemo(() => buildSubagentTranscriptRows({ item, prompt, output, children, active }), [item, prompt, output, children, active]);

  // A run that ends while the user is at the bottom still follows for the render that adds its final report.
  const pinned = useRef(true);
  const follow = useRef({ active, kept: false });
  follow.current = { active, kept: keepFollowingAfterEnd(follow.current.active, active, pinned.current, follow.current.kept) };

  const rememberPinned = useCallback((next: boolean) => {
    pinned.current = next;
  }, []);

  return (
    <VirtualList
      ariaLabel="Subagent transcript"
      role="log"
      ariaLive="off"
      items={rows}
      getItemKey={(row) => row.key}
      estimateSize={() => ESTIMATED_ROW_PX}
      layout="centered"
      followBottom={active || follow.current.kept}
      onPinnedChange={rememberPinned}
      jumpLabel="Jump to latest"
      gapClassName="pb-lg"
      renderItem={(row) => <Row row={row} />}
    />
  );
}
