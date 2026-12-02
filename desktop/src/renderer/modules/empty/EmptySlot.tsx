import { Inbox, ListTodo, MessageSquare, Plus, SquareDashed } from "lucide-react";
import { Button, type EmptyStateProps, SlotContainer } from "../../../kit";
import { type SlotProps, useSlotActions, useSlotChrome } from "../../slot";

export function EmptySlot(_props: SlotProps) {
  const chrome = useSlotChrome();
  const actions = useSlotActions();

  const emptyProps: EmptyStateProps = {
    icon: <SquareDashed className="size-[var(--icon-lg)]" strokeWidth={1.5} aria-hidden />,
    title: "Empty slot",
    description: "Choose a session from the sidebar or open a panel in this slot.",
    testId: "empty-slot-state",
    action: (
      <>
        {actions.openLatestSession ? (
          <Button
            size="sm"
            variant="primary"
            icon={<MessageSquare className="size-[var(--icon-sm)]" strokeWidth={1.5} aria-hidden />}
            onClick={actions.openLatestSession}
          >
            Open latest session
          </Button>
        ) : (
          <Button size="sm" variant="primary" icon={<Plus className="size-[var(--icon-sm)]" strokeWidth={1.5} aria-hidden />} onClick={actions.newSession}>
            New session
          </Button>
        )}
        <Button
          size="sm"
          variant="secondary"
          icon={<Inbox className="size-[var(--icon-sm)]" strokeWidth={1.5} aria-hidden />}
          onClick={() => actions.openInThisSlot({ kind: "inbox", title: "Approvals Inbox", subtitle: "2 pending requests" })}
        >
          Approvals
        </Button>
        <Button
          size="sm"
          variant="secondary"
          icon={<ListTodo className="size-[var(--icon-sm)]" strokeWidth={1.5} aria-hidden />}
          onClick={() => actions.openInThisSlot({ kind: "tasks", title: "Workitems & Tasks", subtitle: "Gate E1 queue" })}
        >
          Tasks
        </Button>
        {actions.canClose ? (
          <Button size="sm" variant="ghost" onClick={actions.close}>
            Close slot
          </Button>
        ) : null}
      </>
    ),
  };

  return <SlotContainer chrome={chrome} layout="full" empty emptyProps={emptyProps} />;
}
