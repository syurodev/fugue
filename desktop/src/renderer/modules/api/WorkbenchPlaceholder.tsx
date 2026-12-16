// What the slot shows for a request until the request editor exists (S1e fills it): the request's name, method and file, and nothing
// that can send. Reads the request from the list the sidebar holds, so it never calls the host on its own.

import { FileText } from "lucide-react";
import { Badge, EmptyState, ServerText } from "../../../kit";
import type { ApiRequestSummaryVM } from "../../data";
import { methodChip, methodHue } from "./model/tree";

export function WorkbenchPlaceholder({ request }: { readonly request: ApiRequestSummaryVM }) {
  return (
    <div data-part="api-workbench" data-testid="api-workbench" className="flex min-h-0 flex-1 flex-col">
      <EmptyState
        icon={<FileText className="size-[var(--icon-md)]" strokeWidth={1.5} aria-hidden />}
        title="Request workbench"
        description="The request editor and the response pane arrive in a later step. This request's file is listed in the sidebar."
        action={
          <div className="flex min-w-0 items-center gap-sm">
            <Badge variant="hue" hue={methodHue(request.method)} code>
              {methodChip(request.method)}
            </Badge>
            <span className="min-w-0 truncate text-body text-fg">
              <ServerText text={request.name} />
            </span>
          </div>
        }
      />
    </div>
  );
}

export function ImportPlaceholder() {
  return (
    <div data-part="api-import" data-testid="api-import" className="flex min-h-0 flex-1 flex-col">
      <EmptyState title="Import from a cURL command" description="Pasting a cURL command to make a request arrives in a later step." />
    </div>
  );
}
