// A channel message as safe segments. The text of a message is written by an
// agent or by the user and is untrusted: it is drawn as text, inline code and
// code blocks, with `#n` made into a jump chip. Links, HTML and images are
// never built from it.

export type MessageSegment =
  | { readonly kind: "text"; readonly text: string }
  | { readonly kind: "code"; readonly text: string }
  | { readonly kind: "fence"; readonly language: string; readonly text: string }
  | { readonly kind: "ref"; readonly seq: number };

const FENCE = /```([^\n`]*)\n([\s\S]*?)(?:```|$)/g;
const INLINE = /`([^`\n]+)`/g;
const REF = /(^|[\s([])#(\d{1,15})(?=$|[\s).,:;!?\]])/g;

function textSegments(text: string): MessageSegment[] {
  const out: MessageSegment[] = [];
  let last = 0;
  for (const m of text.matchAll(REF)) {
    const lead = m[1] ?? "";
    const at = (m.index ?? 0) + lead.length;
    const seq = Number.parseInt(m[2] ?? "", 10);
    if (!Number.isSafeInteger(seq) || seq <= 0) continue;
    if (at > last) out.push({ kind: "text", text: text.slice(last, at) });
    out.push({ kind: "ref", seq });
    last = at + 1 + (m[2]?.length ?? 0);
  }
  if (last < text.length) out.push({ kind: "text", text: text.slice(last) });
  return out;
}

function inlineSegments(text: string): MessageSegment[] {
  const out: MessageSegment[] = [];
  let last = 0;
  for (const m of text.matchAll(INLINE)) {
    const at = m.index ?? 0;
    if (at > last) out.push(...textSegments(text.slice(last, at)));
    out.push({ kind: "code", text: m[1] ?? "" });
    last = at + m[0].length;
  }
  if (last < text.length) out.push(...textSegments(text.slice(last)));
  return out;
}

export function parseMessage(text: string): readonly MessageSegment[] {
  const out: MessageSegment[] = [];
  let last = 0;
  for (const m of text.matchAll(FENCE)) {
    const at = m.index ?? 0;
    if (at > last) out.push(...inlineSegments(text.slice(last, at)));
    out.push({ kind: "fence", language: (m[1] ?? "").trim(), text: (m[2] ?? "").replace(/\n$/, "") });
    last = at + m[0].length;
  }
  if (last < text.length) out.push(...inlineSegments(text.slice(last)));
  return out;
}
