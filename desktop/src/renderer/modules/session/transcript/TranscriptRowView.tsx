import { memo } from "react";
import type { PendingInteractionVM, TranscriptItemVM } from "../../../data";
import { isCodeChangeNotice } from "./codeChangeModel";
import { compactionPhase } from "./compactedModel";
import { isHookNotice } from "./hookModel";
import { RowEnter } from "./RowEnter";
import { CodeChangeRow } from "./rows/CodeChangeRow";
import { CompactedRow } from "./rows/CompactedRow";
import { HookRow } from "./rows/HookRow";
import { LiveTurnRow } from "./rows/LiveTurnRow";
import { AssistantRow, ReasoningRow, UserRow } from "./rows/MessageRows";
import { NoticeRow, PlanRow, QuietRow } from "./rows/OtherRows";
import { PendingApproval } from "./rows/PendingApproval";
import { TurnDiffRow } from "./rows/TurnDiffRow";
import { VendorExitRow } from "./rows/VendorExitRow";
import { WorkGroup } from "./rows/WorkGroup";
import { isTurnDiffItem } from "./turnDiffModel";
import type { TranscriptRow } from "./turnModel";
import { isVendorExitNotice } from "./vendorExitModel";

export type RenderRow =
  | TranscriptRow
  | { readonly type: "pending-request"; readonly key: string; readonly request: PendingInteractionVM }
  /** The live state of the running turn: never part of the stored transcript. */
  | { readonly type: "live-turn"; readonly key: string; readonly label: string; readonly tokens: string; readonly cancellable?: boolean };

const sameItems = (a: readonly TranscriptItemVM[], b: readonly TranscriptItemVM[]): boolean => a.length === b.length && a.every((item, i) => item === b[i]);

/** Two rows draw the same when they hold the same item objects: an unchanged row is skipped while another streams. */
export function sameRow(a: RenderRow, b: RenderRow): boolean {
  if (a.type !== b.type || a.key !== b.key) return false;
  if (a.type === "work" && b.type === "work") return sameItems(a.items, b.items);
  if (a.type === "pending-request" && b.type === "pending-request") return a.request === b.request;
  if (a.type === "live-turn" && b.type === "live-turn") {
    return a.label === b.label && a.tokens === b.tokens && Boolean(a.cancellable) === Boolean(b.cancellable);
  }
  if (a.type === "assistant" && b.type === "assistant") return a.item === b.item && a.footer === b.footer;
  if ("item" in a && "item" in b) return a.item === b.item;
  return false;
}

/** The item whose arrival makes the row enter: the item itself, a work group's first item. */
function enterId(row: RenderRow): string | null {
  if (row.type === "work") return row.items[0]?.id ?? null;
  if (row.type === "pending-request" || row.type === "live-turn" || row.type === "pending") return null;
  return row.item.id;
}

function RowBody({ row }: { readonly row: RenderRow }) {
  switch (row.type) {
    case "user":
      return <UserRow item={row.item} />;
    case "assistant":
      return <AssistantRow item={row.item} footer={row.footer} />;
    case "reasoning":
      return <ReasoningRow item={row.item} />;
    case "work":
      return <WorkGroup groupKey={row.key} items={row.items} />;
    case "pending-request":
      return <PendingApproval request={row.request} />;
    case "live-turn":
      return <LiveTurnRow label={row.label} tokens={row.tokens} cancellable={row.cancellable} />;
    case "pending":
      return null;
    case "other":
      if (row.item.kind === "plan") return <PlanRow item={row.item} />;
      if (compactionPhase(row.item) !== undefined) return <CompactedRow item={row.item} />;
      if (isHookNotice(row.item)) return <HookRow item={row.item} />;
      if (isVendorExitNotice(row.item)) return <VendorExitRow item={row.item} />;
      if (isCodeChangeNotice(row.item)) return <CodeChangeRow item={row.item} />;
      if (isTurnDiffItem(row.item)) return <TurnDiffRow item={row.item} />;
      if (row.item.kind === "notice") return <NoticeRow item={row.item} />;
      return <QuietRow item={row.item} />;
  }
}

export const TranscriptRowView = memo(
  function TranscriptRowView({ row }: { readonly row: RenderRow }) {
    const id = enterId(row);
    return id === null ? (
      <RowBody row={row} />
    ) : (
      <RowEnter itemId={id}>
        <RowBody row={row} />
      </RowEnter>
    );
  },
  (prev, next) => sameRow(prev.row, next.row),
);
