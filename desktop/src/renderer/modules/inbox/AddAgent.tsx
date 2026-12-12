import { Plus } from "lucide-react";
import { useState } from "react";
import { Button, Select, TextField } from "../../../kit";

/** The inline form that adds one agent to the proposal. */
export function AddAgent({
  roles,
  repos,
  disabled,
  onAdd,
}: {
  readonly roles: readonly string[];
  /** The repositories the host listed under a root that is not a repository; null when the new agent needs no repository (FUG-220). */
  readonly repos: readonly string[] | null;
  readonly disabled: boolean;
  readonly onAdd: (role: string, goal: string, repo: string) => void;
}) {
  const [open, setOpen] = useState(false);
  const [role, setRole] = useState("");
  const [goal, setGoal] = useState("");
  const [repo, setRepo] = useState("");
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
  const ready = role !== "" && goal.trim() !== "" && (repos === null || repo !== "");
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
      {repos !== null ? (
        <div data-part="proposal-add-repo" className="flex flex-col gap-xs">
          <Select
            label="Repository for new task"
            placeholder="Choose a repository"
            options={repos.map((r) => ({ value: r, label: r }))}
            value={repo === "" ? null : repo}
            disabled={disabled || repos.length === 0}
            onValueChange={(v) => setRepo(v ?? "")}
          />
          <span className="text-caption text-fg-muted">
            {repos.length === 0
              ? "The workspace folder is not a repository and no repositories were found under it."
              : "The workspace folder is not a repository, so the new agent works in the repository you pick."}
          </span>
        </div>
      ) : null}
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
            onAdd(role, goal, repo);
            setRole("");
            setRepo("");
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
