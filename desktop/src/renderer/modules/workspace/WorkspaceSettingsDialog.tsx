// Workspace settings (DA-E20, §5.3.1): the name and the roots the workspace
// has, on the same folder list as New workspace. Nothing is sent until Save,
// which runs one chain: rename, removes, edits, adds, each a compare-and-swap
// on the hash the step before returned. A stale hash puts a banner with Reload
// on top and sends nothing more; any other failure stays on its own row.

import { FolderPen } from "lucide-react";
import { useRef, useState } from "react";
import { Banner, Dialog, Switch, TextField } from "../../../kit";
import { checkWorkspaceName, classifyWorkspaceError, useHostData, useLang, useLanguageServers, useWorkspaceDetail, type WorkspaceDetailVM } from "../../data";
import { applyStepToRows, failedRowKey, planSave, runChain } from "./changeChain";
import { rowProblems, rowsDirty, rowsFromRoots } from "./folderRows";
import { SourceFoldersList } from "./SourceFoldersList";
import { useFolderRows } from "./useFolderRows";

export interface WorkspaceSettingsDialogProps {
  readonly workspaceId: string;
  readonly open: boolean;
  readonly onOpenChange: (open: boolean) => void;
  readonly pickFolder?: () => Promise<string | null>;
}

export function WorkspaceSettingsDialog({ workspaceId, open, onOpenChange, pickFolder }: WorkspaceSettingsDialogProps) {
  const detail = useWorkspaceDetail(workspaceId, open);
  // A reload remounts the form from the freshly read detail; a refetch caused by a topic event does not.
  const [generation, setGeneration] = useState(0);
  const { refetch } = detail;
  if (!open || !detail.data) return null;
  const reload = async () => {
    await refetch();
    setGeneration((g) => g + 1);
  };
  return <SettingsForm key={generation} initial={detail.data} onOpenChange={onOpenChange} pickFolder={pickFolder} onReload={reload} />;
}

interface FormProps {
  readonly initial: WorkspaceDetailVM;
  readonly onOpenChange: (open: boolean) => void;
  readonly pickFolder?: () => Promise<string | null>;
  readonly onReload: () => Promise<void>;
}

function SettingsForm({ initial, onOpenChange, pickFolder, onReload }: FormProps) {
  const data = useHostData();
  const folders = useFolderRows(() => rowsFromRoots(initial.roots));
  const [name, setName] = useState(initial.name);
  const [showErrors, setShowErrors] = useState(false);
  const [busy, setBusy] = useState(false);
  const [nameError, setNameError] = useState<string | null>(null);
  const [banner, setBanner] = useState<{ readonly message: string; readonly stale: boolean } | null>(null);
  const baseline = useRef(initial);
  const inFlight = useRef(false);
  // Language servers (FUG-268): shown once the host reports a known server; saved after the chain, on the host's own hash.
  const lang = useLang();
  const servers = useLanguageServers(initial.id, true) ?? [];
  const consentNow = servers.some((s) => s.consent === "allow");
  const [allowServers, setAllowServers] = useState<boolean | undefined>();
  const serversDirty = allowServers !== undefined && allowServers !== consentNow;

  const nameProblem = checkWorkspaceName(name);
  const dirty = name.trim() !== baseline.current.name || rowsDirty(folders.rows) || serversDirty;
  const problems = showErrors ? rowProblems(folders.rows) : [];

  const save = async () => {
    if (inFlight.current) return;
    setShowErrors(true);
    if (nameProblem || rowProblems(folders.current()).length > 0) return;
    inFlight.current = true;
    setBusy(true);
    setNameError(null);
    setBanner(null);
    try {
      const steps = planSave(baseline.current, name, folders.current());
      const outcome = await runChain(data.workspaces, baseline.current, steps, (step) => folders.update((rows) => applyStepToRows(rows, step)));
      if (outcome.baseline) baseline.current = outcome.baseline;
      if (!outcome.failed) {
        if (serversDirty && lang) await lang.setConsent(initial.id, allowServers);
        onOpenChange(false);
        return;
      }
      const { step, failure } = outcome.failed;
      if (failure.kind === "config_changed") {
        setBanner({ message: "This workspace changed somewhere else since you opened these settings. Reload to see the current settings.", stale: true });
        return;
      }
      const rowKey = failedRowKey(step);
      if (rowKey) folders.update((rows) => rows.map((row) => (row.key === rowKey ? { ...row, error: failure.message } : row)));
      else setNameError(failure.message);
    } catch (error) {
      setBanner({ message: classifyWorkspaceError(error).message, stale: false });
    } finally {
      inFlight.current = false;
      setBusy(false);
    }
  };

  return (
    <Dialog
      open
      onOpenChange={onOpenChange}
      title="Workspace settings"
      primaryLabel="Save"
      primaryDisabled={!dirty}
      onPrimary={() => void save()}
      busy={busy}
      className="[--dialog-w:520px]"
    >
      <div className="flex flex-col gap-xl pb-md" data-part="workspace-settings">
        {banner ? (
          <Banner
            kind="danger"
            message={banner.message}
            actionLabel={banner.stale ? "Reload" : undefined}
            onAction={banner.stale ? () => void onReload() : undefined}
          />
        ) : null}
        <TextField
          label="Workspace name"
          icon={<FolderPen className="size-[var(--icon-sm)] text-icon-muted" strokeWidth={1.5} aria-hidden />}
          value={name}
          disabled={busy}
          error={nameError ?? (showErrors && nameProblem ? nameProblem : undefined)}
          onValueChange={(value) => {
            setName(value);
            setNameError(null);
          }}
        />
        <SourceFoldersList rows={folders.rows} problems={problems} disabled={busy} pickFolder={pickFolder} {...folders.handlers} />
        {servers.length > 0 ? (
          <div data-part="language-servers" className="flex flex-col gap-xs">
            <Switch label="Allow language servers to run" checked={allowServers ?? consentNow} disabled={busy} onCheckedChange={setAllowServers} />
            <p className="m-0 text-caption text-fg-muted">
              Go to definition runs the language servers installed on this machine (
              {servers
                .filter((s) => s.installed)
                .map((s) => s.server)
                .join(", ") || "none installed"}
              ). A language server can run code from the project.
            </p>
          </div>
        ) : null}
      </div>
    </Dialog>
  );
}
