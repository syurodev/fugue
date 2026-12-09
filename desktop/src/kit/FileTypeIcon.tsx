import { cn } from "./cn";
import { FILE_EXTENSIONS, FILE_ICONS, FILE_NAMES, type FileIconColor, type FileIconGlyph, FOLDER_NAMES } from "./fileIconData";

export type FileTypeIconSize = "xs" | "sm" | "md";

export interface FileTypeIconProps {
  /** File or folder name/path used to resolve the Symbols icon. */
  readonly name: string;
  readonly folder?: boolean;
  readonly size?: FileTypeIconSize;
  readonly className?: string;
}

const SIZE_CLASS: Record<FileTypeIconSize, string> = {
  xs: "size-[var(--icon-xs)]",
  sm: "size-[var(--icon-sm)]",
  md: "size-[var(--icon-md)]",
};

const COLOR_CLASS: Record<FileIconColor, string> = {
  red: "text-[var(--palette-red)]",
  orange: "text-[var(--palette-orange)]",
  yellow: "text-[var(--palette-yellow)]",
  green: "text-[var(--palette-green)]",
  teal: "text-[var(--palette-teal)]",
  blue: "text-[var(--palette-blue)]",
  violet: "text-[var(--palette-violet)]",
  pink: "text-[var(--palette-pink)]",
  gray: "text-icon-muted",
};

const FALLBACK_FILE_ICON = "document";
const FALLBACK_FOLDER_ICON = "folder";
const FALLBACK_GLYPH: FileIconGlyph = { color: "gray" };

/** Resolves a file or folder path to its Symbols icon key: exact filename -> compound/leaf extension -> generic fallback. */
export function resolveFileIconName(path: string, folder = false): string {
  const base = path.trim().split(/[/\\]/).pop()?.toLowerCase() ?? "";
  if (folder) {
    return (base && FOLDER_NAMES[base]) || FALLBACK_FOLDER_ICON;
  }
  if (!base) return FALLBACK_FILE_ICON;

  const byName = FILE_NAMES[base];
  if (byName && FILE_ICONS[byName]) return byName;

  // Try compound extensions first (e.g. "d.ts" before "ts"), skipping a leading dot on dotfiles.
  let dot = base.indexOf(".", base.startsWith(".") ? 1 : 0);
  while (dot !== -1 && dot + 1 < base.length) {
    const ext = base.slice(dot + 1);
    const byExt = FILE_EXTENSIONS[ext];
    if (byExt && FILE_ICONS[byExt]) return byExt;
    dot = base.indexOf(".", dot + 1);
  }

  return FILE_ICONS[FALLBACK_FILE_ICON] ? FALLBACK_FILE_ICON : "text";
}

/** Resolves a file or folder path to its Symbols glyph definition. */
export function resolveFileIcon(path: string, folder = false): FileIconGlyph {
  const key = resolveFileIconName(path, folder);
  return FILE_ICONS[key] ?? FILE_ICONS[FALLBACK_FILE_ICON] ?? FILE_ICONS.text ?? FALLBACK_GLYPH;
}

/** Symbols (vscode-symbols) file/folder type icon colored via theme palette tokens. */
export function FileTypeIcon({ name, folder = false, size = "sm", className }: FileTypeIconProps) {
  const glyph = resolveFileIcon(name, folder);
  return (
    <svg viewBox="0 0 24 24" fill="none" className={cn("shrink-0", SIZE_CLASS[size], COLOR_CLASS[glyph.color], className)} aria-hidden>
      {glyph.fill ? <path d={glyph.fill} fill="currentColor" /> : null}
      {glyph.fillEvenOdd ? <path d={glyph.fillEvenOdd} fill="currentColor" fillRule="evenodd" clipRule="evenodd" /> : null}
      {glyph.stroke ? (
        <path
          d={glyph.stroke}
          stroke="currentColor"
          strokeWidth={glyph.strokeWidth ?? 1.5}
          strokeLinecap={glyph.lineCap ?? "round"}
          strokeLinejoin={glyph.lineJoin ?? "round"}
        />
      ) : null}
    </svg>
  );
}
