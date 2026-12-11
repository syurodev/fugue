import { FileText, X } from "lucide-react";
import { useMemo } from "react";
import { cn, FileTypeIcon, ShadcnTabs, ShadcnTabsList, ShadcnTabsTrigger, SlotContainer } from "../../../kit";
import { useVendorSessions } from "../../data";
import { closeFileTab, type SlotProps, useSlotActions, useSlotChrome } from "../../slot";
import { FileViewer } from "./FileViewer";

const baseName = (path: string): string => path.replace(/\/+$/, "").split("/").pop() || path;

/**
 * The File companion slot (FUG-261): the files a session's transcript pointed at, one tab each, beside the session.
 * The tabs live on the pane, so opening a file that is already open only focuses its tab. Read-only for now; the
 * viewer is built so a lite editor can take its place.
 */
export function FileSlot({ pane }: SlotProps) {
  const chrome = useSlotChrome();
  const actions = useSlotActions();
  const { data: sessions = [] } = useVendorSessions();
  const session = sessions.find((s) => s.sessionId === pane.sessionId);
  const workspaceId = session?.workspaceId ?? pane.workspaceId ?? "";
  const rootName = session?.rootName ?? "";
  const files = useMemo(() => pane.files ?? [], [pane.files]);
  const active = files.find((f) => f.path === pane.activeFile) ?? files.at(-1);

  const select = (path: string) => actions.openInThisSlot({ ...pane, activeFile: path });
  const close = (path: string) => {
    const next = closeFileTab(files, active?.path, path);
    if (next.files.length === 0 && actions.canClose) actions.close();
    else actions.openInThisSlot({ ...pane, files: next.files, activeFile: next.active });
  };

  return (
    <SlotContainer
      chrome={chrome}
      layout="flush"
      scroll="virtual"
      empty={files.length === 0}
      emptyProps={{
        icon: <FileText className="size-[var(--icon-md)]" strokeWidth={1.5} aria-hidden />,
        title: "No file open",
        description: "Click a file in the transcript to read it here.",
      }}
    >
      {active ? (
        <>
          <ShadcnTabs value={active.path} onValueChange={(v) => typeof v === "string" && select(v)} className="shrink-0 gap-0">
            <ShadcnTabsList
              variant="line"
              aria-label="Open files"
              data-part="file-tabs"
              className="h-9 w-full justify-start gap-0 overflow-x-auto rounded-none border-b border-border-subtle p-0"
            >
              {files.map((f) => (
                <div key={f.path} data-part="file-tab" className="group/file-tab relative flex shrink-0 items-center">
                  <ShadcnTabsTrigger value={f.path} title={f.path} className={cn("h-9 flex-none gap-xs rounded-none ps-md pe-7 text-small")}>
                    <FileTypeIcon name={f.path} size="xs" />
                    <span className="max-w-[14rem] truncate">{baseName(f.path)}</span>
                  </ShadcnTabsTrigger>
                  <button
                    type="button"
                    aria-label={`Close ${baseName(f.path)}`}
                    onClick={() => close(f.path)}
                    className="kit-focus-ring absolute end-1 z-sticky flex size-5 cursor-pointer items-center justify-center rounded-sm text-icon-muted hover:bg-hover-wash hover:text-fg"
                  >
                    <X className="size-3" strokeWidth={1.75} aria-hidden />
                  </button>
                </div>
              ))}
            </ShadcnTabsList>
          </ShadcnTabs>
          <FileViewer key={active.path} workspaceId={workspaceId} rootName={rootName} tab={active} />
        </>
      ) : null}
    </SlotContainer>
  );
}
