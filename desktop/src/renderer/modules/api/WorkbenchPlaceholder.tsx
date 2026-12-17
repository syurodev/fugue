// What the slot shows for an import until the importers exist (S1f and S1g).

import { EmptyState } from "../../../kit";

export function ImportPlaceholder() {
  return (
    <div data-part="api-import" data-testid="api-import" className="flex min-h-0 flex-1 flex-col">
      <EmptyState title="Import from a cURL command" description="Pasting a cURL command to make a request arrives in a later step." />
    </div>
  );
}
