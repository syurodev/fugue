import { useState } from "react";
import { Button, Dialog } from "../../kit";
import type { UnsavedSource } from "../slot";

/** What is being closed while some files have unsaved changes. */
export interface UnsavedAsk {
  readonly title: string;
  readonly names: readonly string[];
  /** The files that hold an open database transaction (FUG-293): closing rolls it back. */
  readonly transactions?: readonly string[];
  /** Saves them all; true when every one was written. */
  readonly saveAll: () => Promise<boolean>;
  /** Rolls the open transactions back, before the close goes on. */
  readonly rollbackAll?: () => Promise<boolean>;
  /** Carries on with the close the user asked for. */
  readonly proceed: () => void;
  /** The user backed out. */
  readonly cancel?: () => void;
}

/** The question for one registered source: its unsaved files and its open transactions. */
export function askOf(title: string, source: UnsavedSource, proceed: () => void): UnsavedAsk {
  return {
    title,
    names: source.names(),
    transactions: source.transactions?.() ?? [],
    saveAll: source.saveAll,
    ...(source.rollbackAll ? { rollbackAll: source.rollbackAll } : {}),
    proceed,
  };
}

/** The question before a slot or the window closes with unsaved editor buffers (FE-07): Save, Discard or Cancel. */
export function UnsavedDialog({ ask, onDone }: { readonly ask: UnsavedAsk | null; readonly onDone: () => void }) {
  const [busy, setBusy] = useState(false);
  const shown = ask?.names.slice(0, 6) ?? [];
  const more = (ask?.names.length ?? 0) - shown.length;
  const open = ask?.transactions ?? [];
  const openShown = open.slice(0, 6);
  const hasFiles = (ask?.names.length ?? 0) > 0;
  // Ending the close the user asked for: open transactions end first (a rolled-back one is gone, so there is nothing to carry on past).
  const leave = () => {
    if (!ask) return;
    setBusy(true);
    void (ask.rollbackAll?.() ?? Promise.resolve(true)).then((ended) => {
      setBusy(false);
      if (!ended) return;
      onDone();
      ask.proceed();
    });
  };
  return (
    <Dialog
      open={ask !== null}
      onOpenChange={(isOpen) => {
        if (isOpen) return;
        ask?.cancel?.();
        onDone();
      }}
      variant="confirm"
      title={ask?.title ?? ""}
      description={
        hasFiles
          ? "These files have changes that are only in this window. They are lost if you close without saving."
          : "These files have a database transaction that is still open. Closing rolls it back: nothing it changed is kept."
      }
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
          <Button variant="danger" disabled={busy} onClick={leave}>
            {hasFiles ? "Discard" : "Roll back and close"}
          </Button>
          {hasFiles ? (
            <Button
              variant="primary"
              busy={busy}
              onClick={() => {
                if (!ask) return;
                setBusy(true);
                void ask.saveAll().then((saved) => {
                  setBusy(false);
                  if (!saved) return;
                  if (open.length > 0) leave();
                  else {
                    onDone();
                    ask.proceed();
                  }
                });
              }}
            >
              Save all
            </Button>
          ) : null}
        </>
      }
    >
      {hasFiles ? (
        <ul data-part="unsaved-files" className="m-0 list-disc ps-xl text-body text-fg">
          {shown.map((name, i) => (
            // The same name can be open twice (two files called index.ts), so the position is part of the key.
            // biome-ignore lint/suspicious/noArrayIndexKey: names are not unique and the list is static while shown
            <li key={`${i}:${name}`}>{name}</li>
          ))}
          {more > 0 ? <li className="list-none text-fg-muted">and {more} more</li> : null}
        </ul>
      ) : null}
      {open.length > 0 ? (
        <>
          {hasFiles ? (
            <p className="m-0 mt-md text-body text-fg-muted">These also hold a database transaction that is still open. Closing rolls it back.</p>
          ) : null}
          <ul data-part="open-transactions" className="m-0 list-disc ps-xl text-body text-fg">
            {openShown.map((name, i) => (
              // biome-ignore lint/suspicious/noArrayIndexKey: names are not unique and the list is static while shown
              <li key={`${i}:${name}`}>{name}</li>
            ))}
            {open.length > openShown.length ? <li className="list-none text-fg-muted">and {open.length - openShown.length} more</li> : null}
          </ul>
        </>
      ) : null}
    </Dialog>
  );
}
