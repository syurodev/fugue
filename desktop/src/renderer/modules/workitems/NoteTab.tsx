import { useEffect, useState } from "react";
import { Banner, Button } from "../../../kit";
import { useWorkItemWrite, type WorkItemDetailVM, workItemFailureText } from "../../data";

export function NoteTab({ item }: { readonly item: WorkItemDetailVM }) {
  const write = useWorkItemWrite((actions2, args: { itemId: string; revision: number; markdown: string }) =>
    actions2.updateNote(args.itemId, args.revision, args.markdown),
  );
  const [text, setText] = useState(item.note?.markdown ?? "");
  const saved = item.note?.markdown ?? "";
  useEffect(() => {
    setText(saved);
  }, [saved]);
  const dirty = text !== saved;
  return (
    <div className="flex flex-col gap-sm overflow-y-auto p-md pb-lg">
      {item.vaultLocked ? <Banner kind="warning" message="The vault is locked, so the note is hidden." /> : null}
      <textarea
        aria-label="Work item note"
        data-testid="workitem-note"
        value={text}
        onChange={(event) => setText(event.target.value)}
        placeholder="Write a note for this work item (markdown)"
        className="kit-focus-ring min-h-40 w-full resize-y rounded-md bg-fill-soft p-sm font-mono text-code-small text-fg placeholder:text-placeholder"
      />
      <div className="flex items-center gap-sm">
        <Button
          size="sm"
          variant="secondary"
          disabled={!dirty}
          onClick={() => void write.write({ itemId: item.itemId, revision: item.revision, markdown: text }).catch(() => undefined)}
          data-testid="workitem-note-save"
        >
          Save note
        </Button>
        {dirty ? <span className="text-caption text-fg-muted">Unsaved changes</span> : null}
        {write.error ? <Banner kind="danger" message={workItemFailureText(write.error) ?? "The change was refused."} /> : null}
      </div>
    </div>
  );
}
