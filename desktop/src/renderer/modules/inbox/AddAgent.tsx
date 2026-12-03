import { Plus } from "lucide-react";
import { useState } from "react";
import { Button, Select, TextField } from "../../../kit";

/** The inline form that adds one agent to the proposal. */
export function AddAgent({
  roles,
  disabled,
  onAdd,
}: {
  readonly roles: readonly string[];
  readonly disabled: boolean;
  readonly onAdd: (role: string, goal: string) => void;
}) {
  const [open, setOpen] = useState(false);
  const [role, setRole] = useState("");
  const [goal, setGoal] = useState("");
  if (roles.length === 0) return null;
  if (!open) {
    return (
      <div>
        <Button
          size="sm"
          variant="bordered"
          icon={<Plus className="size-[var(--icon-xs)]" strokeWidth={1.5} aria-hidden />}
          disabled={disabled}
          onClick={() => setOpen(true)}
        >
          Add an agent
        </Button>
      </div>
    );
  }
  const ready = role !== "" && goal.trim() !== "";
  return (
    <div data-part="proposal-add" className="flex flex-col gap-sm rounded-md border border-border p-md">
      <Select
        label="Role for new task"
        placeholder="Choose a role"
        options={roles.map((r) => ({ value: r, label: r }))}
        value={role === "" ? null : role}
        disabled={disabled}
        onValueChange={(v) => setRole(v ?? "")}
      />
      <TextField label="New task goal" placeholder="Describe the task" value={goal} disabled={disabled} onValueChange={setGoal} />
      <div className="flex justify-end gap-sm">
        <Button size="sm" variant="ghost" onClick={() => setOpen(false)}>
          Cancel
        </Button>
        <Button
          size="sm"
          variant="secondary"
          disabled={disabled || !ready}
          onClick={() => {
            onAdd(role, goal);
            setRole("");
            setGoal("");
            setOpen(false);
          }}
        >
          Add task
        </Button>
      </div>
    </div>
  );
}
