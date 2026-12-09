import type { PromptAttachmentInput } from "../../../data";

/** Host attachment limits (mirroring `internal/vendor/attachment.go`). */
export const MAX_ATTACHMENTS = 10;
export const MAX_ATTACHMENT_BYTES = 20 * 1024 * 1024;
export const MAX_ATTACHMENT_TOTAL_BYTES = 25 * 1024 * 1024;
export const MAX_INLINE_TEXT_BYTES = 512 * 1024;
export const MAX_ATTACHMENT_NAME_LEN = 100;

export interface AttachmentCapability {
  readonly imageInput: boolean;
  readonly fileInput: boolean;
}

export interface DraftAttachment {
  readonly id: string;
  readonly name: string;
  readonly mediaType: string;
  readonly size: number;
  readonly data: Uint8Array;
  readonly previewUrl?: string;
}

export type AttachmentKind = "image" | "pdf" | "text" | "unknown";

const IMAGE_TYPES: ReadonlySet<string> = new Set(["image/png", "image/jpeg", "image/gif", "image/webp"]);

const TEXT_MIME_ALIASES: ReadonlySet<string> = new Set([
  "application/json",
  "application/xml",
  "application/javascript",
  "application/typescript",
  "application/x-yaml",
  "application/toml",
]);

const TEXT_EXTENSIONS: ReadonlySet<string> = new Set([
  "txt",
  "md",
  "markdown",
  "json",
  "yaml",
  "yml",
  "toml",
  "xml",
  "csv",
  "log",
  "ts",
  "tsx",
  "js",
  "jsx",
  "mjs",
  "cjs",
  "go",
  "py",
  "rs",
  "java",
  "c",
  "h",
  "cpp",
  "hpp",
  "sh",
  "zsh",
  "bash",
  "sql",
  "css",
  "html",
  "proto",
  "graphql",
  "diff",
  "patch",
]);

function extensionOf(name: string): string {
  const dot = name.lastIndexOf(".");
  if (dot < 0 || dot === name.length - 1) return "";
  return name.slice(dot + 1).toLowerCase();
}

const BIDI_CONTROLS: ReadonlySet<number> = new Set([0x200e, 0x200f, 0x202a, 0x202b, 0x202c, 0x202d, 0x202e, 0x2066, 0x2067, 0x2068, 0x2069]);

/** Strips path prefixes, ASCII control characters, and Unicode bidi overrides, bounded to 100 code points. */
export function sanitizeAttachmentName(raw: string): string {
  const base = raw.split(/[\\/]/).pop() ?? "";
  const safe = Array.from(base)
    .filter((ch) => {
      const cp = ch.codePointAt(0);
      if (cp === undefined) return false;
      if (cp < 0x20 || cp === 0x7f) return false;
      return !BIDI_CONTROLS.has(cp);
    })
    .slice(0, MAX_ATTACHMENT_NAME_LEN)
    .join("")
    .trim();
  return safe || "attachment";
}

const UTF8_DECODER = new TextDecoder("utf-8", { fatal: true });

export function isValidUtf8Text(bytes: Uint8Array): boolean {
  if (bytes.includes(0)) return false;
  try {
    UTF8_DECODER.decode(bytes);
    return true;
  } catch {
    return false;
  }
}

export function normalizeMediaType(fileName: string, rawType: string): string {
  const mt = rawType.split(";")[0]?.trim().toLowerCase() ?? "";
  if (IMAGE_TYPES.has(mt) || mt === "application/pdf" || mt.startsWith("text/")) return mt;
  if (TEXT_MIME_ALIASES.has(mt)) return "text/plain";
  if (mt === "" || mt === "application/octet-stream") {
    if (TEXT_EXTENSIONS.has(extensionOf(fileName))) return "text/plain";
  }
  return mt;
}

export function classifyAttachment(mediaType: string): AttachmentKind {
  const mt = mediaType.split(";")[0]?.trim().toLowerCase() ?? "";
  if (IMAGE_TYPES.has(mt)) return "image";
  if (mt === "application/pdf") return "pdf";
  if (mt.startsWith("text/")) return "text";
  return "unknown";
}

export function formatAttachmentSize(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${Math.round(bytes / 1024)} KB`;
  return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
}

export function acceptAttribute(capability: AttachmentCapability): string {
  const parts: string[] = [];
  if (capability.imageInput) parts.push("image/png", "image/jpeg", "image/gif", "image/webp");
  if (capability.fileInput) parts.push("application/pdf");
  parts.push("text/*");
  for (const ext of TEXT_EXTENSIONS) parts.push(`.${ext}`);
  return parts.join(",");
}

export function validateAttachmentAddition(
  existing: readonly Pick<DraftAttachment, "size">[],
  candidate: { readonly name: string; readonly mediaType: string; readonly size: number },
  capability: AttachmentCapability,
): string | null {
  if (existing.length >= MAX_ATTACHMENTS) {
    return `You can attach at most ${MAX_ATTACHMENTS} files per prompt.`;
  }
  if (candidate.size <= 0) {
    return `"${candidate.name}" is empty.`;
  }
  const kind = classifyAttachment(candidate.mediaType);
  if (kind === "unknown") {
    return `"${candidate.name}" has an unsupported file type.`;
  }
  if (kind === "image" && !capability.imageInput) {
    return "This vendor does not support image attachments.";
  }
  if (kind === "pdf" && !capability.fileInput) {
    return "This vendor does not support PDF attachments.";
  }
  if (kind === "text" && candidate.size > MAX_INLINE_TEXT_BYTES) {
    return `"${candidate.name}" exceeds the ${formatAttachmentSize(MAX_INLINE_TEXT_BYTES)} text attachment limit.`;
  }
  if (candidate.size > MAX_ATTACHMENT_BYTES) {
    return `"${candidate.name}" exceeds the ${formatAttachmentSize(MAX_ATTACHMENT_BYTES)} file size limit.`;
  }
  const totalBytes = existing.reduce((sum, item) => sum + item.size, 0);
  if (totalBytes + candidate.size > MAX_ATTACHMENT_TOTAL_BYTES) {
    return `Total attachments exceed the ${formatAttachmentSize(MAX_ATTACHMENT_TOTAL_BYTES)} turn limit.`;
  }
  return null;
}

export function validateAttachmentsForCapability(
  attachments: readonly Pick<DraftAttachment, "name" | "mediaType">[],
  capability: AttachmentCapability,
): string | null {
  for (const item of attachments) {
    const kind = classifyAttachment(item.mediaType);
    if (kind === "image" && !capability.imageInput) {
      return `This vendor does not support image attachment "${item.name}".`;
    }
    if (kind === "pdf" && !capability.fileInput) {
      return `This vendor does not support PDF attachment "${item.name}".`;
    }
  }
  return null;
}

export async function readFilesAsAttachments(
  files: readonly File[],
  existing: readonly DraftAttachment[],
  capability: AttachmentCapability,
): Promise<{ readonly added: readonly DraftAttachment[]; readonly error: string | null }> {
  const added: DraftAttachment[] = [];
  let firstError: string | null = null;
  for (const file of files) {
    const safeName = sanitizeAttachmentName(file.name);
    const mediaType = normalizeMediaType(safeName, file.type);
    const err = validateAttachmentAddition([...existing, ...added], { name: safeName, mediaType, size: file.size }, capability);
    if (err !== null) {
      if (firstError === null) firstError = err;
      continue;
    }
    const bytes = new Uint8Array(await file.arrayBuffer());
    if (classifyAttachment(mediaType) === "text" && !isValidUtf8Text(bytes)) {
      if (firstError === null) firstError = `"${safeName}" is not valid UTF-8 text.`;
      continue;
    }
    const previewUrl = classifyAttachment(mediaType) === "image" && typeof URL.createObjectURL === "function" ? URL.createObjectURL(file) : undefined;
    added.push({
      id: crypto.randomUUID(),
      name: safeName,
      mediaType,
      size: bytes.byteLength,
      data: bytes,
      previewUrl,
    });
  }
  return { added, error: firstError };
}

export function revokeAttachmentPreviews(attachments: readonly DraftAttachment[]): void {
  if (typeof URL.revokeObjectURL !== "function") return;
  for (const item of attachments) {
    if (item.previewUrl) URL.revokeObjectURL(item.previewUrl);
  }
}

export function toPromptAttachments(attachments: readonly DraftAttachment[]): readonly PromptAttachmentInput[] {
  return attachments.map(({ name, mediaType, data }) => ({ name, mediaType, data }));
}
