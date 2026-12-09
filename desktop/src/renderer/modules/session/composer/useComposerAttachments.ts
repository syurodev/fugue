import { useCallback, useEffect, useMemo, useRef, useState } from "react";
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
  validateAttachmentAddition,
  validateAttachmentsForCapability,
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
  /** Clears attachments from draft state without revoking preview URLs (transfers ownership to a queue item). */
  readonly detachAttachments: () => readonly DraftAttachment[];
  /** Replaces current draft attachments (revoking any previous previews) without revoking `next`. */
  readonly replaceAttachments: (next: readonly DraftAttachment[]) => void;
  readonly toPayload: () => readonly PromptAttachmentInput[];
}

export function useComposerAttachments({ storageKey, capability }: UseComposerAttachmentsInput): ComposerAttachmentsController {
  const [stored, setStored] = useDraftAttachments(storageKey);
  const [local, setLocal] = useState<readonly DraftAttachment[]>([]);
  const attachments = storageKey !== undefined ? stored : local;
  const setAttachments = storageKey !== undefined ? setStored : setLocal;

  const attachmentsRef = useRef(attachments);
  attachmentsRef.current = attachments;
  const [error, setError] = useState<string | undefined>();

  // Local (non-persisted) drafts own their preview object URLs for this component's lifetime.
  useEffect(() => {
    if (storageKey !== undefined) return;
    return () => revokeAttachmentPreviews(attachmentsRef.current);
  }, [storageKey]);

  const addFiles = useCallback(
    async (files: readonly File[]) => {
      if (files.length === 0) return;
      const result = await readFilesAsAttachments(files, attachmentsRef.current, capability);
      let nextError = result.error;
      const accepted: DraftAttachment[] = [];
      const rejected: DraftAttachment[] = [];
      // Re-validate against latest attachmentsRef.current in case concurrent addFiles calls raced.
      for (const item of result.added) {
        const err = validateAttachmentAddition([...attachmentsRef.current, ...accepted], item, capability);
        if (err !== null) {
          if (nextError === null) nextError = err;
          rejected.push(item);
        } else {
          accepted.push(item);
        }
      }
      if (rejected.length > 0) revokeAttachmentPreviews(rejected);
      setError(nextError ?? undefined);
      if (accepted.length > 0) {
        setAttachments([...attachmentsRef.current, ...accepted]);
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

  const detachAttachments = useCallback(() => {
    const current = attachmentsRef.current;
    setAttachments([]);
    setError(undefined);
    return current;
  }, [setAttachments]);

  const replaceAttachments = useCallback(
    (next: readonly DraftAttachment[]) => {
      revokeAttachmentPreviews(attachmentsRef.current);
      setAttachments(next);
      setError(undefined);
    },
    [setAttachments],
  );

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

  const capabilityError = useMemo(() => validateAttachmentsForCapability(attachments, capability) ?? undefined, [attachments, capability]);
  const accept = useMemo(() => acceptAttribute(capability), [capability]);
  const toPayload = useCallback(() => toPromptAttachments(attachmentsRef.current), []);

  return {
    attachments,
    chipItems,
    error: error ?? capabilityError,
    accept,
    addFiles,
    removeAttachment,
    clearAttachments,
    detachAttachments,
    replaceAttachments,
    toPayload,
  };
}
