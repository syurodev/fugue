import { describe, expect, it } from "vitest";
import {
  acceptAttribute,
  classifyAttachment,
  formatAttachmentSize,
  MAX_ATTACHMENT_BYTES,
  MAX_ATTACHMENT_TOTAL_BYTES,
  MAX_ATTACHMENTS,
  MAX_INLINE_TEXT_BYTES,
  normalizeMediaType,
  readFilesAsAttachments,
  validateAttachmentAddition,
} from "./attachmentModel";

describe("attachmentModel", () => {
  it("normalizes image, pdf, text aliases, and code extensions", () => {
    expect(normalizeMediaType("shot.png", "image/png")).toBe("image/png");
    expect(normalizeMediaType("spec.pdf", "application/pdf")).toBe("application/pdf");
    expect(normalizeMediaType("data.json", "application/json; charset=utf-8")).toBe("text/plain");
    expect(normalizeMediaType("main.go", "")).toBe("text/plain");
    expect(normalizeMediaType("notes.md", "application/octet-stream")).toBe("text/plain");
    expect(normalizeMediaType("archive.zip", "application/zip")).toBe("application/zip");
  });

  it("classifies normalized media types", () => {
    expect(classifyAttachment("image/webp")).toBe("image");
    expect(classifyAttachment("application/pdf")).toBe("pdf");
    expect(classifyAttachment("text/markdown")).toBe("text");
    expect(classifyAttachment("application/zip")).toBe("unknown");
  });

  it("enforces vendor capabilities, counts, and byte limits", () => {
    const fullCap = { imageInput: true, fileInput: true };
    const textOnly = { imageInput: false, fileInput: false };

    expect(validateAttachmentAddition([], { name: "a.png", mediaType: "image/png", size: 100 }, textOnly)).toContain("image");
    expect(validateAttachmentAddition([], { name: "a.pdf", mediaType: "application/pdf", size: 100 }, textOnly)).toContain("PDF");
    expect(validateAttachmentAddition([], { name: "empty.txt", mediaType: "text/plain", size: 0 }, fullCap)).toContain("empty");
    expect(validateAttachmentAddition([], { name: "bin.exe", mediaType: "application/octet-stream", size: 100 }, fullCap)).toContain("unsupported");
    expect(validateAttachmentAddition([], { name: "huge.txt", mediaType: "text/plain", size: MAX_INLINE_TEXT_BYTES + 1 }, fullCap)).toContain(
      "text attachment limit",
    );
    expect(validateAttachmentAddition([], { name: "huge.png", mediaType: "image/png", size: MAX_ATTACHMENT_BYTES + 1 }, fullCap)).toContain("file size limit");

    const many = Array.from({ length: MAX_ATTACHMENTS }, () => ({ size: 10 }));
    expect(validateAttachmentAddition(many, { name: "x.txt", mediaType: "text/plain", size: 10 }, fullCap)).toContain(`${MAX_ATTACHMENTS}`);

    expect(validateAttachmentAddition([{ size: MAX_ATTACHMENT_TOTAL_BYTES - 5 }], { name: "x.png", mediaType: "image/png", size: 10 }, fullCap)).toContain(
      "turn limit",
    );

    expect(validateAttachmentAddition([], { name: "ok.png", mediaType: "image/png", size: 1024 }, fullCap)).toBeNull();
  });

  it("builds accept attribute and human-readable sizes", () => {
    expect(acceptAttribute({ imageInput: false, fileInput: false })).not.toContain("image/png");
    expect(acceptAttribute({ imageInput: true, fileInput: true })).toContain("image/png,image/jpeg,image/gif,image/webp,application/pdf");
    expect(formatAttachmentSize(512)).toBe("512 B");
    expect(formatAttachmentSize(2048)).toBe("2 KB");
    expect(formatAttachmentSize(3 * 1024 * 1024)).toBe("3.0 MB");
  });

  it("reads valid files and reports the first validation error", async () => {
    const good = new File(["hello"], "hello.ts", { type: "" });
    const bad = new File([""], "empty.txt", { type: "text/plain" });
    const res = await readFilesAsAttachments([good, bad], [], { imageInput: true, fileInput: true });
    expect(res.added).toHaveLength(1);
    expect(res.added[0]?.name).toBe("hello.ts");
    expect(res.added[0]?.mediaType).toBe("text/plain");
    expect(res.error).toContain("empty");
  });
});
