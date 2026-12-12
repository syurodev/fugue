// The hosts of ~/.ssh/config (FUG-287, ssh.mdx §6). Picking one fills a new form; nothing is saved until the user
// saves it. The host reads six keywords only and reports what it skipped as a line number and a reason code, never
// the file's text, so that is all that shows here.

import { Banner, Dialog, ScrollArea, Spinner } from "../../../kit";
import { endpointOf, type SshImportCandidateVM, sshFailureText, useSshImport } from "../../data";
import { ServerText } from "./ServerText";

export interface SshImportDialogProps {
  readonly onPick: (candidate: SshImportCandidateVM) => void;
  readonly onClose: () => void;
}

export function SshImportDialog({ onPick, onClose }: SshImportDialogProps) {
  const read = useSshImport(true);
  const candidates = read.data?.candidates ?? [];
  const issues = read.data?.issues ?? [];
  return (
    <Dialog
      open
      onOpenChange={(open) => {
        if (!open) onClose();
      }}
      title="Import from ~/.ssh/config"
      description="Pick a host to fill the form. Nothing is saved until you save it. Only Host, HostName, Port, User, IdentityFile and ProxyJump are read."
      cancelLabel="Close"
      onCancel={onClose}
    >
      <div data-part="ssh-import" className="flex flex-col gap-md pb-md">
        {read.isLoading ? (
          <div className="flex items-center gap-sm text-small text-fg-muted">
            <Spinner size="sm" /> Reading ~/.ssh/config
          </div>
        ) : null}
        {read.error ? <Banner kind="danger" message={sshFailureText(read.error)} actionLabel="Retry" onAction={read.refetch} /> : null}
        {read.data && candidates.length === 0 ? (
          <p className="m-0 text-small text-fg-muted">No importable hosts were found. Wildcard hosts are skipped.</p>
        ) : null}
        {candidates.length > 0 ? (
          <ScrollArea className="max-h-[300px]">
            <ul className="m-0 flex list-none flex-col gap-xxs p-0">
              {candidates.map((candidate) => (
                <li key={candidate.alias}>
                  <button
                    type="button"
                    data-part="ssh-import-row"
                    data-alias={candidate.alias}
                    onClick={() => onPick(candidate)}
                    className="kit-focus-ring flex w-full min-w-0 cursor-pointer flex-col gap-xxs rounded-md px-lg py-sm text-left transition-colors duration-[var(--duration-snappy)] hover:bg-hover-wash active:bg-pressed-wash"
                  >
                    <span className="truncate text-body text-fg">
                      <ServerText text={candidate.alias} />
                    </span>
                    <span className="truncate text-small text-fg-muted">
                      <ServerText text={endpointOf(candidate)} />
                      {candidate.keyPath === "" ? null : (
                        <>
                          {" · "}
                          <ServerText text={candidate.keyPath} mono />
                        </>
                      )}
                      {candidate.proxyJump === "" ? null : (
                        <>
                          {" · via "}
                          <ServerText text={candidate.proxyJump} />
                        </>
                      )}
                    </span>
                  </button>
                </li>
              ))}
            </ul>
          </ScrollArea>
        ) : null}
        {issues.length > 0 ? (
          <div data-part="ssh-import-issues" className="flex flex-col gap-xxs">
            <span className="text-caption font-medium text-fg-subtle">Skipped</span>
            {issues.map((issue) => (
              <span key={`${issue.file}:${issue.line}:${issue.reason}`} className="text-small text-fg-muted">
                {issue.file === 0 ? "~/.ssh/config" : `Included file ${issue.file}`}, line {issue.line}: <ServerText text={issue.reason} mono />
              </span>
            ))}
          </div>
        ) : null}
      </div>
    </Dialog>
  );
}
