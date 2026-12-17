// The Body tab (FUG-352, api-client.mdx §4.2): none, text, JSON, XML, form urlencoded, multipart and file. A text body is the kit's
// CodeEditor with the language of its kind and the `{{variable}}` colours of the URL. A file is a path inside the workspace, chosen
// with the file dialog; the renderer never reads it.

import { Plus, Trash2 } from "lucide-react";
import { useRef, useState } from "react";
import {
  Button,
  CodeEditor,
  type CodeEditorHandle,
  FilePathField,
  IconButton,
  Select,
  type SelectOption,
  Switch,
  type TemplateVariables,
  TextField,
} from "../../../../kit";
import type { ApiBodyKind, ApiBodyVM, ApiMultipartVM } from "../../../data";
import { KeyValueTable } from "./KeyValueTable";
import { EMPTY_PART, removeAt, setAt } from "./model/draftOps";

const ICON = "size-[var(--icon-sm)]";

const KINDS: readonly SelectOption[] = [
  { value: "none", label: "None" },
  { value: "text", label: "Text" },
  { value: "json", label: "JSON" },
  { value: "xml", label: "XML" },
  { value: "form_urlencoded", label: "Form (urlencoded)" },
  { value: "multipart", label: "Multipart form" },
  { value: "file", label: "File" },
];

const FILE_NAMES: Partial<Record<ApiBodyVM["kind"], string>> = { text: "body.txt", json: "body.json", xml: "body.xml" };

/** The file dialog hands back an absolute path; a request holds one inside the workspace, so it is made relative to the root or refused. */
export type WorkspacePick = () => Promise<string | null>;

export interface BodyTabProps {
  readonly body: ApiBodyVM;
  readonly onChange: (body: ApiBodyVM) => void;
  readonly variables: TemplateVariables;
  readonly pick: WorkspacePick | undefined;
  readonly onSend: () => void;
  readonly onSave: () => void;
}

function Parts({
  parts,
  onChange,
  pick,
}: {
  readonly parts: readonly ApiMultipartVM[];
  readonly onChange: (parts: readonly ApiMultipartVM[]) => void;
  readonly pick: WorkspacePick | undefined;
}) {
  // A part has no identity of its own in the file, so the editor gives each one for as long as it is on screen: removing one leaves the others' fields alone.
  const [ids, setIds] = useState<readonly number[]>(() => parts.map((_, i) => i));
  const next = useRef(parts.length);
  return (
    <div data-part="api-multipart" className="flex flex-col gap-md">
      {parts.map((part, i) => {
        const set = (patch: Partial<ApiMultipartVM>) => onChange(setAt(parts, i, { ...part, ...patch }));
        return (
          <fieldset key={ids[i] ?? i} data-part="api-multipart-row" className="m-0 flex flex-col gap-sm rounded-md border border-border-subtle p-md">
            <legend className="px-xs text-caption text-fg-muted">Part {i + 1}</legend>
            <div className="flex items-end gap-sm">
              <div className="min-w-0 flex-1">
                <TextField label="Name" value={part.name} onValueChange={(name) => set({ name })} />
              </div>
              <Switch aria-label={`Part ${i + 1} enabled`} size="sm" checked={part.enabled} onCheckedChange={(enabled) => set({ enabled })} />
              <IconButton
                size="sm"
                variant="ghost"
                label={`Remove part ${i + 1}`}
                icon={<Trash2 className={`${ICON} text-icon-muted`} strokeWidth={1.5} aria-hidden />}
                onClick={() => {
                  setIds(removeAt(ids, i));
                  onChange(removeAt(parts, i));
                }}
              />
            </div>
            {part.filePath === "" ? <TextField label="Text value" value={part.value} onValueChange={(value) => set({ value })} /> : null}
            <FilePathField
              label="File"
              value={part.filePath}
              onChange={(filePath) => set({ filePath, ...(filePath !== "" ? { value: "" } : {}) })}
              {...(pick ? { pick } : {})}
              placeholder="path/inside/the/workspace"
              helper="A path inside the workspace. A part with a file sends the file, not the text."
            />
            <TextField
              label="Content type"
              value={part.contentType}
              placeholder="Chosen from the file when empty"
              onValueChange={(contentType) => set({ contentType })}
            />
          </fieldset>
        );
      })}
      <Button
        size="sm"
        variant="bordered"
        icon={<Plus className={ICON} strokeWidth={1.5} aria-hidden />}
        onClick={() => {
          setIds([...ids, next.current++]);
          onChange([...parts, EMPTY_PART]);
        }}
      >
        Add a part
      </Button>
    </div>
  );
}

export function BodyTab({ body, onChange, variables, pick, onSend, onSave }: BodyTabProps) {
  const editor = useRef<CodeEditorHandle>(null);
  const fileName = FILE_NAMES[body.kind];
  const options = body.kind === "unsupported" ? [{ value: "unsupported", label: `${body.rawKind} (kept as it is)` }, ...KINDS] : KINDS;
  return (
    <div data-part="api-body" className="flex min-w-0 flex-col gap-md">
      <div className="max-w-[320px]">
        <Select
          label="Body type"
          alignItemWithTrigger={false}
          options={options}
          value={body.kind}
          onValueChange={(kind) => kind && onChange({ ...body, kind: kind as ApiBodyKind, rawKind: "" })}
          block
        />
      </div>
      {body.kind === "unsupported" ? (
        <p data-part="api-body-unsupported" className="m-0 text-small text-fg-muted">
          A {body.rawKind} body is not editable here yet. It is sent and saved as it is; choose another type to replace it.
        </p>
      ) : null}
      {body.kind === "none" ? <p className="m-0 text-small text-fg-muted">This request has no body.</p> : null}
      {fileName ? (
        <div data-part="api-body-editor" className="flex h-72 min-h-0 flex-col overflow-hidden rounded-md border border-border-subtle">
          <CodeEditor
            // A new kind is a new language: the editor starts again from the text it holds.
            key={body.kind}
            ref={editor}
            aria-label={`Request body, ${body.kind}`}
            text={body.text}
            fileName={fileName}
            variables={variables}
            onUserEdit={() => onChange({ ...body, text: editor.current?.text() ?? "" })}
            onModEnter={onSend}
            onSave={onSave}
          />
        </div>
      ) : null}
      {body.kind === "form_urlencoded" ? <KeyValueTable rows={body.form} onChange={(form) => onChange({ ...body, form })} noun="Form field" /> : null}
      {body.kind === "multipart" ? <Parts parts={body.multipart} onChange={(multipart) => onChange({ ...body, multipart })} pick={pick} /> : null}
      {body.kind === "file" ? (
        <FilePathField
          label="File to send"
          value={body.filePath}
          onChange={(filePath) => onChange({ ...body, filePath })}
          {...(pick ? { pick } : {})}
          placeholder="path/inside/the/workspace"
          helper="A path inside the workspace. The host reads it when the request is sent."
        />
      ) : null}
    </div>
  );
}
