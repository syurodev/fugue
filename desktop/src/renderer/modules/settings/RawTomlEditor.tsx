// The workspace's fugue.toml as text. Validate asks the host; Save posts the
// text on the hash this editor was loaded with. A stale hash never overwrites:
// the editor says so and offers Reload, which keeps nothing of the old text.

import { useRef, useState } from "react";
import { Banner, Button, Textarea } from "../../../kit";
import { type ConfigIssueVM, classifyWorkspaceError, useHostData, type WorkspaceDetailVM } from "../../data";
import { formatIssue } from "./settingsModel";

export interface RawTomlEditorProps {
  readonly detail: WorkspaceDetailVM;
  readonly onReload: () => Promise<void>;
}

export function RawTomlEditor({ detail, onReload }: RawTomlEditorProps) {
  const data = useHostData();
  // The text and the hash it was loaded on travel together.
  const [text, setText] = useState(detail.rawToml);
  const [base, setBase] = useState({ text: detail.rawToml, hash: detail.configHash });
  const [issues, setIssues] = useState<readonly ConfigIssueVM[] | null>(null);
  const [busy, setBusy] = useState<"validate" | "save" | null>(null);
  const [problem, setProblem] = useState<{ readonly message: string; readonly stale: boolean } | null>(null);
  const [saved, setSaved] = useState(false);
  const inFlight = useRef(false);
  const dirty = text !== base.text;

  const run = async (kind: "validate" | "save", work: () => Promise<void>) => {
    if (inFlight.current) return;
    inFlight.current = true;
    setBusy(kind);
    setProblem(null);
    setSaved(false);
    try {
      await work();
    } catch (failure) {
      const classified = classifyWorkspaceError(failure);
      setProblem({ message: classified.message, stale: classified.kind === "config_changed" });
    } finally {
      inFlight.current = false;
      setBusy(null);
    }
  };

  const validate = () =>
    run("validate", async () => {
      setIssues(await data.workspaces.validateConfig(detail.id, text));
    });

  const save = () =>
    run("save", async () => {
      const found = await data.workspaces.validateConfig(detail.id, text);
      setIssues(found);
      if (found.length > 0) return;
      const next = await data.workspaces.updateConfig(detail.id, text, base.hash);
      setBase({ text, hash: next.configHash });
      setSaved(true);
    });

  return (
    <div className="flex flex-col gap-md" data-part="raw-toml">
      {problem ? (
        <Banner
          kind="danger"
          message={problem.stale ? "This workspace's configuration changed somewhere else. Reload to edit the current one." : problem.message}
          actionLabel={problem.stale ? "Reload" : undefined}
          onAction={problem.stale ? () => void onReload() : undefined}
        />
      ) : null}
      <Textarea
        aria-label="fugue.toml"
        spellCheck={false}
        className="min-h-64 font-mono text-small"
        value={text}
        onChange={(event) => setText(event.target.value)}
      />
      {issues !== null ? (
        issues.length === 0 ? (
          <p role="status" className="m-0 text-small text-fg-muted">
            No problems found.
          </p>
        ) : (
          <ul role="alert" aria-label="Configuration problems" className="m-0 flex list-none flex-col gap-xs p-0 text-small text-status-danger">
            {issues.map((issue) => (
              <li key={`${issue.line}:${issue.column}:${issue.key}:${issue.message}`}>{formatIssue(issue)}</li>
            ))}
          </ul>
        )
      ) : null}
      {saved ? (
        <p role="status" className="m-0 text-small text-fg-muted">
          Saved.
        </p>
      ) : null}
      <div className="flex items-center gap-md">
        <Button size="sm" variant="secondary" busy={busy === "validate"} disabled={busy !== null} onClick={() => void validate()}>
          Validate
        </Button>
        <Button size="sm" variant="primary" busy={busy === "save"} disabled={busy !== null || !dirty} onClick={() => void save()}>
          Save
        </Button>
      </div>
    </div>
  );
}
