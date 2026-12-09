import { useCallback, useMemo, useRef, useState } from "react";
import type { ComposerAttachment } from "../../../../kit";
import type { PromptAttachmentInput } from "../../../data";
import { useDraftAttachments } from "../viewStore";
import {
  type AttachmentCapability,
  acceptAttribute,
  type DraftAttachment,
  formatAttachmentSize,
  readFilesAsAttachments,
  revokeAttachmentPreviews,
  toPromptAttachments,
} from "./attachmentModel";

export interface UseComposerAttachmentsInput {
  /** When set, persists draft attachments in `useViewStore` under this key. */
  readonly storageKey?: string;
  readonly capability: AttachmentCapability;
}

export interface ComposerAttachmentsController {
  readonly attachments: readonly DraftAttachment[];
  readonly chipItems: readonly ComposerAttachment[];
  readonly error: string | undefined;
  readonly accept: string;
  readonly addFiles: (files: readonly File[]) => Promise<void>;
  readonly removeAttachment: (id: string) => void;
  readonly clearAttachments: () => void;
  readonly clearError: () => void;
  readonly toPayload: () => readonly PromptAttachmentInput[];
}

export function useComposerAttachments({ storageKey, capability }: UseComposerAttachmentsInput): ComposerAttachmentsController {
  const [stored, setStored] = useDraftAttachments(storageKey ?? "");
  const [local, setLocal] = useState<readonly DraftAttachment[]>([]);
  const attachments = storageKey !== undefined ? stored : local;
  const setAttachments = storageKey !== undefined ? setStored : setLocal;

  const attachmentsRef = useRef(attachments);
  attachmentsRef.current = attachments;
  const [error, setError] = useState<string | undefined>();

  const addFiles = useCallback(
    async (files: readonly File[]) => {
      if (files.length === 0) return;
      const result = await readFilesAsAttachments(files, attachmentsRef.current, capability);
      setError(result.error ?? undefined);
      if (result.added.length > 0) {
        setAttachments([...attachmentsRef.current, ...result.added]);
      }
    },
    [capability, setAttachments],
  );

  const removeAttachment = useCallback(
    (id: string) => {
      const target = attachmentsRef.current.find((a) => a.id === id);
      if (target) revokeAttachmentPreviews([target]);
      setAttachments(attachmentsRef.current.filter((a) => a.id !== id));
      setError(undefined);
    },
    [setAttachments],
  );

  const clearAttachments = useCallback(() => {
    revokeAttachmentPreviews(attachmentsRef.current);
    setAttachments([]);
    setError(undefined);
  }, [setAttachments]);

  const chipItems = useMemo<readonly ComposerAttachment[]>(
    () =>
      attachments.map((a) => ({
        id: a.id,
        label: a.name,
        sizeLabel: formatAttachmentSize(a.size),
        previewUrl: a.previewUrl,
      })),
    [attachments],
  );

  const accept = useMemo(() => acceptAttribute(capability), [capability]);
  const toPayload = useCallback(() => toPromptAttachments(attachmentsRef.current), []);

  return {
    attachments,
    chipItems,
    error,
    accept,
    addFiles,
    removeAttachment,
    clearAttachments,
    clearError: () => setError(undefined),
    toPayload,
  };
}
