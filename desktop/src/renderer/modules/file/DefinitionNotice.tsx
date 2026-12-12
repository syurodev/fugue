// What the File tab says when go to definition did not end in a jump (file editor §6): the consent to run language servers,
// that none is installed for the language, that there is no definition, or the several definitions to choose from.

import { Banner, Button } from "../../../kit";
import type { DefinitionLocation } from "../../data";
import type { Definition } from "./useDefinition";

const baseName = (path: string): string => path.replace(/\/+$/, "").split("/").pop() || path;

/** The place a definition is, as a list row says it: the file and the 1-based line. */
export function locationLabel(location: DefinitionLocation): string {
  return `${location.insideRoot ? location.path : location.absolutePath}:${location.line + 1}`;
}

export function DefinitionNotice({ definition }: { readonly definition: Definition }) {
  const { notice } = definition;
  if (!notice) return null;
  if (notice.kind === "consent") {
    return (
      <Banner
        kind="warning"
        message="Language servers can run code from this project. Allow them to find definitions in this workspace?"
        className="shrink-0 rounded-none"
        actions={
          <>
            <Button size="sm" variant="primary" onClick={definition.allow}>
              Allow
            </Button>
            <Button size="sm" variant="secondary" onClick={definition.dismiss}>
              Not now
            </Button>
          </>
        }
      />
    );
  }
  if (notice.kind === "no_server") {
    return (
      <Banner
        kind="info"
        message={`No language server for ${notice.language}. Install ${notice.command} to enable Go to definition.`}
        dismissible
        onDismiss={definition.dismiss}
        className="shrink-0 rounded-none"
      />
    );
  }
  if (notice.kind === "message") {
    return <Banner kind="info" message={notice.text} dismissible onDismiss={definition.dismiss} className="shrink-0 rounded-none" />;
  }
  return (
    <div data-part="definition-choices" className="flex shrink-0 flex-col gap-xxs border-b border-border-subtle bg-surface-base px-lg py-sm">
      <span className="text-caption text-fg-muted">{notice.locations.length} definitions</span>
      {notice.locations.map((location) => (
        <Button
          key={`${location.absolutePath}:${location.line}:${location.character}`}
          size="xs"
          variant="ghost"
          className="justify-start font-mono"
          title={location.absolutePath}
          onClick={() => definition.choose(location)}
        >
          <span className="truncate">{baseName(location.insideRoot ? location.path : location.absolutePath)}</span>
          <span className="kit-tabular ms-md text-fg-muted">{locationLabel(location)}</span>
        </Button>
      ))}
    </div>
  );
}
