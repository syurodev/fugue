import { useState } from "react";
import { Badge, Checkbox, PanelCard, SlotContainer } from "../../../kit";
import { useOptionalHostData, useUnknownTasks } from "../../data";
import { type SlotProps, useSlotChrome } from "../../slot";
import { UnknownTaskRecoveryCard } from "./UnknownTaskRecoveryCard";

interface TaskItem {
  readonly id: string;
  readonly key: string;
  readonly title: string;
  readonly done: boolean;
  readonly status: "info" | "success" | "warning";
  readonly badge: string;
}

const TASKS: readonly TaskItem[] = [
  { id: "t-1", key: "E1-01", title: "Platform titlebar & IPC sender guard", done: true, status: "success", badge: "Done" },
  { id: "t-2", key: "E1-02", title: "Multi-window WindowManager + PortBroker isolation", done: true, status: "success", badge: "Done" },
  { id: "t-3", key: "E1-03", title: "Islands rail, collapsible sidebar & SlotGrid presets", done: false, status: "info", badge: "In progress" },
  { id: "t-4", key: "E1-04", title: "Light & Dark Playwright golden screenshots", done: false, status: "warning", badge: "Next" },
];

function UnknownTasksSection() {
  const { tasks } = useUnknownTasks(true);
  if (tasks.length === 0) return null;
  return (
    <div data-testid="tasks-unknown-section" className="flex flex-col gap-sm">
      <div className="text-label text-fg">Tasks needing recovery</div>
      {tasks.map((task) => (
        <UnknownTaskRecoveryCard key={`${task.teamId}:${task.taskId}`} task={task} />
      ))}
    </div>
  );
}

function TasksBody({ tasks, hasHost }: { readonly tasks: readonly TaskItem[]; readonly hasHost: boolean }) {
  const [checkedMap, setCheckedMap] = useState<Record<string, boolean>>(() => Object.fromEntries(tasks.map((t) => [t.id, t.done])));
  return (
    <div className="flex flex-col gap-3">
      {hasHost ? <UnknownTasksSection /> : null}
      <div className="flex items-center justify-between">
        <span className="text-small text-fg-muted">Gate E1 deliverables</span>
        <Badge code>
          {Object.values(checkedMap).filter(Boolean).length}/{tasks.length}
        </Badge>
      </div>
      {tasks.map((task) => {
        const done = Boolean(checkedMap[task.id]);
        return (
          <PanelCard key={task.id}>
            <div className="flex items-center justify-between gap-3">
              <div className="min-w-0 flex-1">
                <Checkbox checked={done} onCheckedChange={(next) => setCheckedMap((prev) => ({ ...prev, [task.id]: next }))} label={task.title} />
              </div>
              <Badge variant="status" status={done ? "success" : task.status}>
                {done ? "Done" : task.badge}
              </Badge>
            </div>
          </PanelCard>
        );
      })}
    </div>
  );
}

export function TasksSlot(_props: SlotProps) {
  const chrome = useSlotChrome();
  const hasHost = useOptionalHostData() !== null;
  return (
    <SlotContainer chrome={chrome} layout="full">
      <TasksBody tasks={TASKS} hasHost={hasHost} />
    </SlotContainer>
  );
}
