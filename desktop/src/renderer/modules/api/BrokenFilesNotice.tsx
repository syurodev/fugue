// The files of the collection the host could not read, and request files that share an id (FUG-351): a compact warning in the sidebar
// that names the paths, so nothing silently drops out of the tree. Every path renders through ServerText.

import { AlertTriangle } from "lucide-react";
import { ServerText } from "../../../kit";
import type { ApiDuplicateIdVM, ApiFileIssueVM } from "../../data";

const SHOWN = 5;

export function BrokenFilesNotice({
  requests,
  environments,
  duplicateIds,
}: {
  readonly requests: readonly ApiFileIssueVM[];
  readonly environments: readonly ApiFileIssueVM[];
  readonly duplicateIds: readonly ApiDuplicateIdVM[];
}) {
  const paths = [...requests, ...environments].map((f) => f.path);
  if (paths.length === 0 && duplicateIds.length === 0) return null;
  return (
    <div
      data-part="api-broken-files"
      role="status"
      className="flex flex-col gap-xs rounded-md bg-tone-warning-bg px-sm py-xs text-caption text-tone-warning-fg"
    >
      {paths.length > 0 ? (
        <>
          <p className="m-0 flex items-center gap-xs font-medium">
            <AlertTriangle className="size-[var(--icon-xs)] shrink-0" strokeWidth={1.5} aria-hidden />
            {paths.length === 1 ? "1 file could not be read" : `${paths.length} files could not be read`}
          </p>
          <ul className="m-0 flex list-none flex-col gap-0.5 p-0">
            {paths.slice(0, SHOWN).map((path) => (
              <li key={path} className="min-w-0 truncate" title={path}>
                <ServerText text={path} />
              </li>
            ))}
            {paths.length > SHOWN ? <li>and {paths.length - SHOWN} more</li> : null}
          </ul>
        </>
      ) : null}
      {duplicateIds.map((d) => (
        <p key={d.id} className="m-0">
          These request files share one id, so history and links cannot tell them apart:{" "}
          {d.paths.map((path, i) => (
            <span key={path}>
              {i > 0 ? ", " : ""}
              <ServerText text={path} />
            </span>
          ))}
        </p>
      ))}
    </div>
  );
}
