import { useState } from "react";
import { Button, Dialog } from "../../kit";

/** What is being closed while some files have unsaved changes. */
export interface UnsavedAsk {
  readonly title: string;
  readonly names: readonly string[];
  /** Saves them all; true when every one was written. */
  readonly saveAll: () => Promise<boolean>;
  /** Carries on with the close the user asked for. */
  readonly proceed: () => void;
  /** The user backed out. */
  readonly cancel?: () => void;
}

/** The question before a slot or the window closes with unsaved editor buffers (FE-07): Save, Discard or Cancel. */
export function UnsavedDialog({ ask, onDone }: { readonly ask: UnsavedAsk | null; readonly onDone: () => void }) {
  const [busy, setBusy] = useState(false);
  const shown = ask?.names.slice(0, 6) ?? [];
  const more = (ask?.names.length ?? 0) - shown.length;
  return (
    <Dialog
      open={ask !== null}
      onOpenChange={(open) => {
        if (open) return;
        ask?.cancel?.();
        onDone();
      }}
      variant="confirm"
      title={ask?.title ?? ""}
      description="These files have changes that are only in this window. They are lost if you close without saving."
      busy={busy}
      footer={
        <>
          <Button
            variant="secondary"
            disabled={busy}
            onClick={() => {
              ask?.cancel?.();
              onDone();
            }}
          >
            Cancel
          </Button>
          <Button
            variant="danger"
            disabled={busy}
            onClick={() => {
              onDone();
              ask?.proceed();
            }}
          >
            Discard
          </Button>
          <Button
            variant="primary"
            busy={busy}
            onClick={() => {
              if (!ask) return;
              setBusy(true);
              void ask.saveAll().then((saved) => {
                setBusy(false);
                if (!saved) return;
                onDone();
                ask.proceed();
              });
            }}
          >
            Save all
          </Button>
        </>
      }
    >
      <ul data-part="unsaved-files" className="m-0 list-disc ps-xl text-body text-fg">
        {shown.map((name, i) => (
          // The same name can be open twice (two files called index.ts), so the position is part of the key.
          // biome-ignore lint/suspicious/noArrayIndexKey: names are not unique and the list is static while shown
          <li key={`${i}:${name}`}>{name}</li>
        ))}
        {more > 0 ? <li className="list-none text-fg-muted">and {more} more</li> : null}
      </ul>
    </Dialog>
  );
}
