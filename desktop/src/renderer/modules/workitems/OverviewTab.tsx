import { Bot, FolderPlus, GitPullRequest } from "lucide-react";
import { useState } from "react";
import { Badge, Banner, Button, Separator, TextField } from "../../../kit";
import { useWorkItemWrite, type WorkItemDetailVM, workItemFailureText } from "../../data";
import { SectionLabel } from "./SectionLabel";

export function OverviewTab({ item, running }: { readonly item: WorkItemDetailVM; readonly running: number }) {
  const write = useWorkItemWrite((actions2, args: { itemId: string; revision: number; roots: readonly { rootName: string; path?: string }[] }) =>
    actions2.setRoots(args.itemId, args.revision, args.roots),
  );
  const [adding, setAdding] = useState(false);
  const [rootName, setRootName] = useState("");
  const [rootPath, setRootPath] = useState("");
  const agentLinks = item.links.filter((link) => link.state === "linked" && (link.targetKind === "session" || link.targetKind === "team"));

  const addRoot = () => {
    if (rootName.trim() === "") return;
    const roots = [
      ...item.roots.map((name) => ({ rootName: name })),
      { rootName: rootName.trim(), ...(rootPath.trim() === "" ? {} : { path: rootPath.trim() }) },
    ];
    void write.write({ itemId: item.itemId, revision: item.revision, roots }).then(
      () => {
        setAdding(false);
        setRootName("");
        setRootPath("");
      },
      () => undefined,
    );
  };

  return (
    <div className="flex flex-col gap-sm overflow-y-auto pb-lg">
      <SectionLabel count={running}>Running agents</SectionLabel>
      {agentLinks.length === 0 ? (
        <p className="px-md text-small text-fg-muted">No sessions or teams are linked to this item yet.</p>
      ) : (
        <ul className="flex flex-col px-md">
          {agentLinks.map((link) => (
            <li key={link.linkId} className="flex h-[var(--row-dense-height)] items-center gap-sm text-small" data-testid="workitem-agent-link">
              <Bot className="size-[var(--icon-sm)] text-icon-muted" strokeWidth={1.5} aria-hidden />
              <span className="min-w-0 flex-1 truncate">{link.targetKind === "session" ? `Session ${link.targetRef}` : `Team ${link.targetRef}`}</span>
              {running > 0 && link.targetKind === "session" ? (
                <Badge variant="status" status="info">
                  running
                </Badge>
              ) : null}
            </li>
          ))}
        </ul>
      )}
      <Separator />
      <SectionLabel count={item.pullRequests.length}>Pull requests</SectionLabel>
      {item.pullRequests.length === 0 ? (
        <p className="px-md text-small text-fg-muted">No pull requests reference this item.</p>
      ) : (
        <ul className="flex flex-col px-md">
          {item.pullRequests.map((pr) => (
            <li key={`${pr.repo}#${pr.number}`} className="flex h-[var(--row-dense-height)] min-w-0 items-center gap-sm text-small" data-testid="workitem-pr">
              <GitPullRequest className="size-[var(--icon-sm)] shrink-0 text-icon-muted" strokeWidth={1.5} aria-hidden />
              <span className="min-w-0 truncate font-mono text-code-small text-fg-muted">{pr.repo}</span>
              <span className="kit-tabular shrink-0 font-mono text-code-small">#{pr.number}</span>
              {pr.title !== "" ? <span className="min-w-0 flex-1 truncate text-fg-muted">{pr.title}</span> : <span className="flex-1" />}
              {pr.reviewDecision !== "" ? <Badge variant="neutral">{pr.reviewDecision}</Badge> : null}
              {pr.draft ? <Badge variant="neutral">draft</Badge> : null}
              <CIBadge ci={pr.combinedCI} />
            </li>
          ))}
        </ul>
      )}
      <Separator />
      <SectionLabel count={item.roots.length}>Repositories</SectionLabel>
      <ul className="flex flex-col px-md">
        {item.roots.map((root) => (
          <li key={root} className="flex h-[var(--row-dense-height)] items-center gap-sm text-small" data-testid="workitem-root">
            <span className="font-mono text-code-small">{root}</span>
          </li>
        ))}
      </ul>
      <div className="px-md">
        {adding ? (
          <div className="flex flex-col gap-xs rounded-md border border-border-subtle p-sm" data-testid="workitem-add-repo-form">
            <TextField ariaLabel="Repository name" placeholder="Repository name (workspace root)" value={rootName} onValueChange={setRootName} />
            <TextField ariaLabel="Path" placeholder="Path (only when new to the workspace)" value={rootPath} onValueChange={setRootPath} />
            <div className="flex gap-xs">
              <Button size="sm" variant="secondary" onClick={addRoot} disabled={rootName.trim() === ""}>
                Add
              </Button>
              <Button size="sm" variant="ghost" onClick={() => setAdding(false)}>
                Cancel
              </Button>
            </div>
          </div>
        ) : (
          <Button
            size="sm"
            variant="ghost"
            icon={<FolderPlus className="size-[var(--icon-sm)]" strokeWidth={1.5} aria-hidden />}
            onClick={() => setAdding(true)}
            data-testid="workitem-add-repo"
          >
            Add repo
          </Button>
        )}
        {write.error ? <Banner kind="danger" message={workItemFailureText(write.error) ?? "The change was refused."} /> : null}
      </div>
    </div>
  );
}

export function CIBadge({ ci }: { readonly ci: WorkItemDetailVM["pullRequests"][number]["combinedCI"] }) {
  const LABELS = { none: "no checks", success: "CI passing", pending: "CI running", failure: "CI failing" } as const;
  return (
    <Badge variant={ci === "none" ? "neutral" : "status"} status={ci === "failure" ? "danger" : ci === "pending" ? "warning" : "success"}>
      {LABELS[ci]}
    </Badge>
  );
}
