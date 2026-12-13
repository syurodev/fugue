// The export sheet (FUG-306): format, header row and, for a file that exists, confirm replacing it; then progress with Cancel. It is
// opened from the table menu of the tree and from a result (`openExport`), and mounted once by the Database slot. The save dialog is the
// main process's; this sheet only ever holds the file's name.

import { FileDown } from "lucide-react";
import { useEffect, useState } from "react";
import { Banner, Button, ChoiceField, Sheet, SheetContent, SheetDescription, SheetFooter, SheetHeader, SheetTitle, Spinner, Switch } from "../../../../kit";
import { EXPORT_FORMAT_INFO, EXPORT_FORMATS, type ExportFormat } from "../../../data";
import {
  DEFAULT_EXPORT_OPTIONS,
  type ExportOptions,
  type ExportState,
  type ExportTarget,
  exportFailureText,
  formatAvailable,
  formatBytes,
  takesHeaderOption,
} from "./exportModel";
import { exportRequestStore, useExportTarget, useIsExportHost } from "./exportStore";
import { type ExportFlow, useExportFlow } from "./useExportFlow";

const FORMAT_LABEL: Readonly<Record<ExportFormat, string>> = { csv: "CSV", tsv: "TSV", json: "JSON", markdown: "Markdown", sql: "SQL" };

/** The sheet for the target the store holds; renders nothing while there is none. */
export function ExportSheetHost() {
  const target = useExportTarget();
  const lead = useIsExportHost();
  return target && lead ? <ExportSheet key={`${target.workspaceId}:${target.name}`} target={target} /> : null;
}

function ExportSheet({ target }: { readonly target: ExportTarget }) {
  const flow = useExportFlow(target);
  const [options, setOptions] = useState<ExportOptions>(DEFAULT_EXPORT_OPTIONS);
  const busy = flow.state.phase === "choosing" || flow.state.phase === "running";
  const close = () => exportRequestStore.getState().close();

  // A format the result cannot take (SQL for a result that is not one table) is never the chosen one.
  useEffect(() => {
    if (!formatAvailable(target, options.format)) setOptions((o) => ({ ...o, format: "csv" }));
  }, [target, options.format]);

  return (
    <Sheet
      open
      onOpenChange={(isOpen) => {
        // Closing while the file is being written would leave the user without a Cancel: the sheet stays until the export ends or is canceled.
        if (!isOpen && !busy) close();
      }}
    >
      <SheetContent data-part="export-sheet" aria-describedby="export-sheet-description">
        <SheetHeader className="pt-xl">
          <FileDown className="mt-xxs size-[var(--icon-md)] shrink-0 text-icon-muted" strokeWidth={1.5} aria-hidden />
          <div className="flex min-w-0 flex-1 flex-col gap-xs">
            <SheetTitle>Export {target.name}</SheetTitle>
            <SheetDescription id="export-sheet-description">
              {target.source.kind === "table"
                ? "Every row of the table is written to a file you choose."
                : "The whole result is written to a file you choose, not only the rows on screen."}
            </SheetDescription>
          </div>
        </SheetHeader>
        <ExportBody target={target} options={options} onOptions={setOptions} flow={flow} />
        <ExportFooter options={options} flow={flow} onClose={close} />
      </SheetContent>
    </Sheet>
  );
}

function ExportBody({
  target,
  options,
  onOptions,
  flow,
}: {
  readonly target: ExportTarget;
  readonly options: ExportOptions;
  readonly onOptions: (next: ExportOptions) => void;
  readonly flow: ExportFlow;
}) {
  const { state } = flow;
  const locked = state.phase !== "options";
  return (
    <div className="flex min-h-0 flex-1 flex-col gap-lg overflow-y-auto px-lg" data-part="export-body" data-phase={state.phase}>
      <ChoiceField
        label="Format"
        value={options.format}
        disabled={locked}
        options={EXPORT_FORMATS.map((f) => ({ value: f, label: FORMAT_LABEL[f], disabled: !formatAvailable(target, f) }))}
        onChange={(format) => onOptions({ ...options, format })}
      />
      <p className="m-0 text-small text-fg-muted" data-part="export-format-note">
        {EXPORT_FORMAT_INFO[options.format].label} file, saved as .{EXPORT_FORMAT_INFO[options.format].extension} by default.
        {options.format === "csv" || options.format === "tsv" ? " Cells a spreadsheet would run as a formula are marked with a leading quote." : ""}
      </p>
      {takesHeaderOption(options.format) ? (
        <Switch label="Include a header row" checked={options.header} disabled={locked} onCheckedChange={(header) => onOptions({ ...options, header })} />
      ) : null}
      <ExportStatus state={state} flow={flow} />
    </div>
  );
}

function ExportStatus({ state, flow }: { readonly state: ExportState; readonly flow: ExportFlow }) {
  switch (state.phase) {
    case "options":
      return state.error ? <Banner kind={state.error === "canceled" ? "info" : "danger"} message={exportFailureText(state.error)} /> : null;
    case "choosing":
      return (
        <div className="flex items-center gap-sm text-small text-fg-muted" role="status">
          <Spinner size="sm" />
          Waiting for the save dialog…
        </div>
      );
    case "confirm":
      return (
        <div className="flex flex-col gap-md" data-part="export-confirm">
          <Banner kind="warning" message={`${state.grant.fileName} already exists.`} />
          <Switch label="Replace the existing file" checked={state.replace} onCheckedChange={flow.setReplace} />
        </div>
      );
    case "running":
      return <Running fileName={state.fileName} />;
    case "done":
      return (
        <Banner
          kind="info"
          title="Export finished"
          message={`Wrote ${state.rows.toLocaleString("en-US")} ${state.rows === 1 ? "row" : "rows"} (${formatBytes(state.bytes)}) to ${state.fileName}.`}
        />
      );
  }
}

function Running({ fileName }: { readonly fileName: string }) {
  const [seconds, setSeconds] = useState(0);
  useEffect(() => {
    // Elapsed time is read from the clock, not counted in ticks, so a fixed clock gives a stable picture.
    const started = Date.now();
    const timer = setInterval(() => setSeconds(Math.floor((Date.now() - started) / 1000)), 1000);
    return () => clearInterval(timer);
  }, []);
  return (
    <div className="flex items-center gap-sm text-small text-fg-muted" role="status" data-part="export-running">
      <Spinner size="sm" />
      <span className="min-w-0 truncate">Writing {fileName}…</span>
      <span className="kit-tabular ms-auto shrink-0">{seconds} s</span>
    </div>
  );
}

function ExportFooter({ options, flow, onClose }: { readonly options: ExportOptions; readonly flow: ExportFlow; readonly onClose: () => void }) {
  const { state } = flow;
  return (
    <SheetFooter className="justify-end">
      {state.phase === "running" ? (
        <Button variant="bordered" onClick={flow.cancel}>
          Cancel export
        </Button>
      ) : state.phase === "done" ? (
        <Button variant="primary" onClick={onClose}>
          Done
        </Button>
      ) : (
        <>
          <Button variant="bordered" disabled={state.phase === "choosing"} onClick={onClose}>
            Close
          </Button>
          {state.phase === "confirm" ? (
            <Button variant="primary" disabled={!state.replace} onClick={() => flow.confirm(options)}>
              Replace and export
            </Button>
          ) : (
            <Button variant="primary" busy={state.phase === "choosing"} disabled={state.phase === "choosing"} onClick={() => flow.choose(options)}>
              Choose file…
            </Button>
          )}
        </>
      )}
    </SheetFooter>
  );
}
