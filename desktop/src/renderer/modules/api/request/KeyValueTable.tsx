// The key and value table of Params, Headers and form bodies (FUG-352): a per-row enable switch, one field each for the name and the value,
// a remove button, and a blank row at the end that becomes a row when it is typed in. The kit has no DataGrid yet (ui-kit §6.30 designs it
// with the first module that needs one), so this is the kit's `table` on its fields: a request holds a handful of rows, and a row is
// editable text, which the read-only result grid of the Database module is not.

import { ListPlus, Table2, Trash2 } from "lucide-react";
import { useRef, useState } from "react";
import {
  Button,
  CodeEditor,
  type CodeEditorHandle,
  IconButton,
  Switch,
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
  TextField,
} from "../../../../kit";
import type { ApiKvVM } from "../../../data";
import { EMPTY_KV, kvToText, removeAt, setAt, textToKv } from "./model/draftOps";

const ICON = "size-[var(--icon-sm)]";

export interface KeyValueTableProps {
  readonly rows: readonly ApiKvVM[];
  readonly onChange: (rows: readonly ApiKvVM[]) => void;
  /** What the rows are, for the accessible names: "Query parameter", "Header", "Form field". */
  readonly noun: string;
  readonly keyLabel?: string;
}

export function KeyValueTable({ rows, onChange, noun, keyLabel = "Name" }: KeyValueTableProps) {
  const [bulk, setBulk] = useState(false);
  const editor = useRef<CodeEditorHandle>(null);
  // A row has no identity in the file. Each one gets one while it is on screen, and the blank row keeps its own until it is typed into, so the
  // input being typed in stays the same element and keeps the focus.
  const ids = useRef<number[]>([]);
  const counter = useRef(1);
  const blankId = useRef(0);
  while (ids.current.length < rows.length) {
    ids.current.push(blankId.current);
    blankId.current = counter.current++;
  }
  ids.current.length = rows.length;

  return (
    <div data-part="api-kv" className="flex min-w-0 flex-col gap-sm">
      <div className="flex items-center justify-between gap-sm">
        <span className="text-caption text-fg-muted">{rows.length === 1 ? `1 ${noun.toLowerCase()}` : `${rows.length} ${noun.toLowerCase()}s`}</span>
        <Button
          size="xs"
          variant="bordered"
          icon={bulk ? <Table2 className={ICON} strokeWidth={1.5} aria-hidden /> : <ListPlus className={ICON} strokeWidth={1.5} aria-hidden />}
          onClick={() => setBulk(!bulk)}
        >
          {bulk ? "Table view" : "Bulk edit"}
        </Button>
      </div>
      {bulk ? (
        <div data-part="api-kv-bulk" className="flex h-48 min-h-0 flex-col overflow-hidden rounded-md border border-border-subtle">
          <CodeEditor
            ref={editor}
            aria-label={`${noun}s as text, one name: value per line`}
            text={kvToText(rows)}
            fileName="bulk.txt"
            onUserEdit={() => onChange(textToKv(editor.current?.text() ?? ""))}
          />
        </div>
      ) : (
        <Table>
          <TableHeader>
            <TableRow>
              <TableHead className="w-12 pl-0">On</TableHead>
              <TableHead>{keyLabel}</TableHead>
              <TableHead>Value</TableHead>
              <TableHead className="w-10">
                <span className="sr-only">Remove</span>
              </TableHead>
            </TableRow>
          </TableHeader>
          <TableBody>
            {[...rows, EMPTY_KV].map((row, i) => {
              const pending = i === rows.length;
              const set = (next: ApiKvVM) => onChange(pending ? [...rows, next] : setAt(rows, i, next));
              return (
                <TableRow key={pending ? blankId.current : ids.current[i]} data-part="api-kv-row" data-pending={pending ? "true" : undefined}>
                  <TableCell className="pl-0">
                    <Switch
                      size="sm"
                      aria-label={`${noun} ${i + 1} enabled`}
                      checked={pending ? false : row.enabled}
                      disabled={pending}
                      onCheckedChange={(enabled) => set({ ...row, enabled })}
                    />
                  </TableCell>
                  <TableCell>
                    <TextField
                      ariaLabel={`${noun} ${i + 1} ${keyLabel.toLowerCase()}`}
                      placeholder={keyLabel}
                      value={row.key}
                      onValueChange={(key) => set({ ...row, key })}
                    />
                  </TableCell>
                  <TableCell>
                    <TextField ariaLabel={`${noun} ${i + 1} value`} placeholder="Value" value={row.value} onValueChange={(value) => set({ ...row, value })} />
                  </TableCell>
                  <TableCell className="pr-0">
                    {pending ? null : (
                      <IconButton
                        size="sm"
                        variant="ghost"
                        label={`Remove ${noun.toLowerCase()} ${i + 1}`}
                        icon={<Trash2 className={`${ICON} text-icon-muted`} strokeWidth={1.5} aria-hidden />}
                        onClick={() => {
                          ids.current.splice(i, 1);
                          onChange(removeAt(rows, i));
                        }}
                      />
                    )}
                  </TableCell>
                </TableRow>
              );
            })}
          </TableBody>
        </Table>
      )}
    </div>
  );
}
