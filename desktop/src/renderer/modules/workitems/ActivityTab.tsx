import { X } from "lucide-react";
import { Badge, Banner, IconButton } from "../../../kit";
import { useWorkItemWrite, type WorkItemDetailVM, workItemFailureText } from "../../data";
import { activityRowsOf } from "./workitemsModel";

export function ActivityTab({ item }: { readonly item: WorkItemDetailVM }) {
  const dismiss = useWorkItemWrite((actions2, args: { itemId: string; targetKind: "session" | "team" | "branch" | "pr"; targetRef: string }) =>
    actions2.dismissLink(args.itemId, args.targetKind, args.targetRef),
  );
  const rows = activityRowsOf(item.links);
  return (
    <div className="flex flex-col overflow-y-auto pb-lg" data-testid="workitem-activity">
      {rows.length === 0 ? (
        <p className="px-md py-sm text-small text-fg-muted">Nothing links to this item yet. Keys in prompts, branches and pull requests appear here.</p>
      ) : (
        <ul className="flex flex-col">
          {rows.map(({ link, sourceLabel, targetLabel }) => (
            <li key={link.linkId} className="group flex h-[var(--row-height)] items-center gap-sm px-md text-small" data-testid="workitem-activity-row">
              <span className="min-w-0 flex-1 truncate">{targetLabel}</span>
              <Badge variant="neutral">{sourceLabel}</Badge>
              <IconButton
                size="xs"
                variant="ghost"
                label={`Dismiss ${targetLabel}`}
                className="opacity-0 transition-opacity group-hover:opacity-100 focus-visible:opacity-100"
                onClick={() => void dismiss.write({ itemId: item.itemId, targetKind: link.targetKind, targetRef: link.targetRef }).catch(() => undefined)}
                icon={<X className="size-[var(--icon-xs)]" strokeWidth={1.5} aria-hidden />}
              />
            </li>
          ))}
        </ul>
      )}
      {dismiss.error ? <Banner kind="danger" message={workItemFailureText(dismiss.error) ?? "The change was refused."} /> : null}
    </div>
  );
}
