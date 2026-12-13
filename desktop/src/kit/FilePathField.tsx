import { FolderOpen, X } from "lucide-react";
import type { ReactNode } from "react";
import { Button } from "./Button";
import { IconButton } from "./IconButton";
import { TextField } from "./TextField";

export interface FilePathFieldProps {
  label: string;
  /** Shown after the label (the agent prefill marker of a field an agent filled). */
  labelAdornment?: ReactNode;
  value: string;
  onChange: (path: string) => void;
  /** Opens the operating system's file dialog and resolves with the chosen path, or null on cancel. Absent (a browser preview): no button, the path is typed. */
  pick?: () => Promise<string | null>;
  placeholder?: string;
  helper?: string;
  error?: string;
  disabled?: boolean;
}

/**
 * A path to a file on this machine: an editable field, a "Choose file…" button for the native dialog, and a clear button. Only the
 * path is kept; nothing here reads the file.
 */
export function FilePathField({
  label,
  labelAdornment,
  value,
  onChange,
  pick,
  placeholder = "/path/to/file",
  helper,
  error,
  disabled = false,
}: FilePathFieldProps) {
  const choose = async () => {
    const path = await pick?.();
    if (path) onChange(path);
  };
  return (
    <div data-part="file-path-field" data-label={label} className="flex items-end gap-sm">
      <div className="min-w-0 flex-1">
        <TextField
          label={label}
          labelAdornment={labelAdornment}
          value={value}
          onValueChange={onChange}
          placeholder={placeholder}
          helper={helper}
          error={error}
          disabled={disabled}
        />
      </div>
      {pick ? (
        <Button
          variant="bordered"
          disabled={disabled}
          icon={<FolderOpen className="size-[var(--icon-sm)]" strokeWidth={1.5} aria-hidden />}
          onClick={() => void choose()}
        >
          Choose file…
        </Button>
      ) : null}
      {value !== "" ? (
        <IconButton
          variant="ghost"
          label={`Clear ${label}`}
          disabled={disabled}
          icon={<X className="size-[var(--icon-sm)]" strokeWidth={1.5} aria-hidden />}
          onClick={() => onChange("")}
        />
      ) : null}
    </div>
  );
}
