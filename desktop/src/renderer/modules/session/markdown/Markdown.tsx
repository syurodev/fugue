import { type ComponentProps, type ComponentType, isValidElement, type ReactElement, type ReactNode, useState } from "react";
import { type DefaultComponents, defaultRehypePlugins, defaultRemarkPlugins, defaultUrlTransform, Streamdown } from "streamdown";
import { cn } from "../../../../kit";
import { CodeFence } from "./CodeFence";
import { FileBadge, parseFileRef } from "./FileBadge";
import { LocalImage } from "./LocalImage";
import { classifyImageSrc, isAllowedLink, isPublicImageUrl } from "./urlPolicy";

// A local image path (relative, absolute, ~/ or file:) must reach MessageImage exactly as written. The sanitize and
// harden stages rewrite relative paths and drop file: URLs, so a remark step first wraps the path in this private
// scheme, both stages let that scheme through, and MessageImage unwraps it. The wrapped value is only ever read as
// a path to ask the host about (FUG-156); it never becomes an `src`.
const LOCAL_SCHEME = "fugue-local:";

interface MdNode {
  type: string;
  url?: string;
  children?: MdNode[];
}

function wrapLocalImages(node: MdNode): void {
  if (node.type === "image" && typeof node.url === "string" && classifyImageSrc(node.url) === "local") {
    node.url = LOCAL_SCHEME + encodeURIComponent(node.url);
  }
  for (const child of node.children ?? []) wrapLocalImages(child);
}

const remarkLocalImages = () => (tree: MdNode) => wrapLocalImages(tree);

/** The path a wrapped image `src` carries, or null when `src` is not one of ours. */
function unwrapLocalImage(src: string): string | null {
  if (!src.startsWith(LOCAL_SCHEME)) return null;
  try {
    return decodeURIComponent(src.slice(LOCAL_SCHEME.length));
  } catch {
    return null;
  }
}

const REMARK_PLUGINS = [...Object.values(defaultRemarkPlugins), remarkLocalImages] as NonNullable<React.ComponentProps<typeof Streamdown>["remarkPlugins"]>;

const urlTransform: NonNullable<React.ComponentProps<typeof Streamdown>["urlTransform"]> = (url, key, node) =>
  url.startsWith(LOCAL_SCHEME) ? url : defaultUrlTransform(url, key, node);

// Raw HTML stays off: there is no rehype-raw, so markup in a message is shown as text, never built into DOM.
// Sanitize keeps its defaults plus the private scheme above on `src`. Harden takes origins or "*" as prefixes, not
// bare schemes, so it blocks by protocol (never javascript, data, file or vbscript) and the prefix lists of
// urlPolicy.ts are enforced again where the element is drawn.
const [sanitizePlugin, sanitizeSchema] = defaultRehypePlugins.sanitize as [unknown, { protocols?: { src?: string[] } }];
const [hardenPlugin] = defaultRehypePlugins.harden as [unknown, unknown];
const REHYPE_PLUGINS = [
  [sanitizePlugin, { ...sanitizeSchema, protocols: { ...sanitizeSchema.protocols, src: [...(sanitizeSchema.protocols?.src ?? []), "fugue-local"] } }],
  [
    hardenPlugin,
    { allowedLinkPrefixes: ["*"], allowedImagePrefixes: ["*"], allowedProtocols: ["https:", "http:", "mailto:", LOCAL_SCHEME], allowDataImages: false },
  ],
] as NonNullable<React.ComponentProps<typeof Streamdown>["rehypePlugins"]>;

const HEADINGS: Record<string, string> = {
  h1: "text-heading font-medium text-fg",
  h2: "text-title font-medium text-fg",
  h3: "text-label text-fg",
  h4: "text-label text-fg",
  h5: "text-label text-fg-muted",
  h6: "text-label text-fg-muted",
};

/** Headings of a module start at h3 (H-60 §6), so a message's `#` is an h3. */
function Heading({ depth, children }: { depth: 1 | 2 | 3 | 4 | 5 | 6; children?: ReactNode }) {
  const Tag = (["h3", "h3", "h3", "h4", "h5", "h6"] as const)[depth - 1] ?? "h6";
  return <Tag className={cn("m-0", HEADINGS[`h${depth}`])}>{children}</Tag>;
}

function Paragraph({ children, className }: ComponentProps<"p">) {
  return <p className={cn("m-0 text-prose text-fg", className)}>{children}</p>;
}

function UnorderedList({ children, className }: ComponentProps<"ul">) {
  const taskList = className?.includes("contains-task-list");
  return (
    <ul className={cn("m-0 flex flex-col gap-xs text-prose text-fg", taskList ? "list-none pl-md" : "list-disc list-outside pl-xxl", className)}>{children}</ul>
  );
}

function OrderedList({ children, className }: ComponentProps<"ol">) {
  return <ol className={cn("m-0 flex list-decimal list-outside flex-col gap-xs pl-xxl text-prose text-fg", className)}>{children}</ol>;
}

function ListItem({ children, className }: ComponentProps<"li">) {
  return <li className={cn("text-prose text-fg [&>ol]:mt-xs [&>p:first-child]:inline [&>ul]:mt-xs", className)}>{children}</li>;
}

function Blockquote({ children, className }: ComponentProps<"blockquote">) {
  return (
    <blockquote className={cn("m-0 flex flex-col gap-xs border-s-2 border-border-subtle ps-xl text-prose text-fg-muted", className)}>{children}</blockquote>
  );
}

function HorizontalRule({ className }: ComponentProps<"hr">) {
  return <hr className={cn("my-md border-0 border-t border-border-subtle", className)} />;
}

function Table({ children, className }: ComponentProps<"table">) {
  return (
    <div className="w-full overflow-x-auto rounded-lg border border-border-subtle bg-surface-base">
      <table className={cn("w-full border-collapse text-start text-prose text-fg", className)}>{children}</table>
    </div>
  );
}

function TableHead({ children, className }: ComponentProps<"thead">) {
  return <thead className={cn("border-b border-border-subtle bg-surface-raised", className)}>{children}</thead>;
}

function TableBody({ children, className }: ComponentProps<"tbody">) {
  return <tbody className={cn("divide-y divide-border-subtle", className)}>{children}</tbody>;
}

function TableRow({ children, className }: ComponentProps<"tr">) {
  return <tr className={cn("border-border-subtle", className)}>{children}</tr>;
}

function TableHeaderCell({ children, className }: ComponentProps<"th">) {
  return <th className={cn("whitespace-nowrap px-lg py-md text-start font-medium text-prose text-fg", className)}>{children}</th>;
}

function TableCell({ children, className }: ComponentProps<"td">) {
  return <td className={cn("px-lg py-md text-prose text-fg", className)}>{children}</td>;
}

function Strong({ children, className }: ComponentProps<"strong">) {
  return <strong className={cn("font-semibold text-fg", className)}>{children}</strong>;
}

function Emphasis({ children, className }: ComponentProps<"em">) {
  return <em className={cn("italic", className)}>{children}</em>;
}

function Deleted({ children, className }: ComponentProps<"del">) {
  return <del className={cn("text-fg-muted line-through", className)}>{children}</del>;
}

function Superscript({ children, className }: ComponentProps<"sup">) {
  return <sup className={cn("align-super text-caption", className)}>{children}</sup>;
}

function Subscript({ children, className }: ComponentProps<"sub">) {
  return <sub className={cn("align-sub text-caption", className)}>{children}</sub>;
}

function Link(props: ComponentProps<"a">) {
  const href = props.href;
  if (!isAllowedLink(href)) return <span className="text-fg-muted">{props.children}</span>;
  return (
    <a href={href} target="_blank" rel="noopener noreferrer" title={href} className="text-action underline underline-offset-2">
      {props.children}
    </a>
  );
}

function ImageFallback({ alt }: { readonly alt?: string }) {
  return <span className="text-fg-muted">[image: {alt || "no description"}]</span>;
}

/** A remote image, loaded lazily and without a referrer; private or broken ones show alt text without issuing a request; local ones go through the host (FUG-156). */
function MessageImage(props: ComponentProps<"img">) {
  const [broken, setBroken] = useState(false);
  const src = typeof props.src === "string" ? props.src : "";
  const alt = props.alt;
  const local = unwrapLocalImage(src);
  if (local !== null) return <LocalImage src={local} alt={alt} />;
  const kind = classifyImageSrc(src);
  if (kind !== "remote" || !isPublicImageUrl(src) || broken) return <ImageFallback alt={alt} />;
  return <img src={src} alt={alt ?? ""} loading="lazy" referrerPolicy="no-referrer" onError={() => setBroken(true)} className="h-auto max-w-full rounded-md" />;
}

/** A fence arrives as `<pre><code class="language-x">text</code></pre>`; the shadcn code block draws it. */
function Pre(props: ComponentProps<"pre">) {
  const child = props.children;
  if (!isValidElement(child)) return null;
  const { className, children: text } = (child as ReactElement<{ className?: string; children?: ReactNode }>).props;
  const lang = /language-([^\s]+)/.exec(className ?? "")?.[1] ?? "";
  return <CodeFence code={typeof text === "string" ? text : ""} lang={lang} />;
}

/** Inline code: a chip, or a file badge when it names a file. */
function InlineCode(props: ComponentProps<"code">) {
  const children = props.children;
  const text = typeof children === "string" ? children : "";
  const file = parseFileRef(text);
  if (file) return <FileBadge path={file.path} lines={file.lines} />;
  return <code className="rounded-sm bg-fill-soft px-xs font-mono text-code-small text-fg">{children}</code>;
}

const COMPONENTS: Partial<DefaultComponents> & {
  em: ComponentType<ComponentProps<"em">>;
  del: ComponentType<ComponentProps<"del">>;
} = {
  p: Paragraph,
  ul: UnorderedList,
  ol: OrderedList,
  li: ListItem,
  blockquote: Blockquote,
  hr: HorizontalRule,
  table: Table,
  thead: TableHead,
  tbody: TableBody,
  tr: TableRow,
  th: TableHeaderCell,
  td: TableCell,
  strong: Strong,
  em: Emphasis,
  del: Deleted,
  sup: Superscript,
  sub: Subscript,
  a: Link,
  img: MessageImage,
  pre: Pre,
  code: InlineCode,
  h1: (p) => <Heading depth={1}>{p.children}</Heading>,
  h2: (p) => <Heading depth={2}>{p.children}</Heading>,
  h3: (p) => <Heading depth={3}>{p.children}</Heading>,
  h4: (p) => <Heading depth={4}>{p.children}</Heading>,
  h5: (p) => <Heading depth={5}>{p.children}</Heading>,
  h6: (p) => <Heading depth={6}>{p.children}</Heading>,
};

/**
 * Markdown through Streamdown: it splits into blocks and re-parses only the one still being written.
 * Links open in the system browser through the window-open handler of the main process; there are no
 * plugins (no mermaid, no math, no highlighting here), and fenced code goes to our own code block.
 */
export function Markdown({ text, streaming = false }: { readonly text: string; readonly streaming?: boolean }) {
  return (
    <div data-part="markdown" className="min-w-0 text-prose text-fg">
      <Streamdown
        mode={streaming ? "streaming" : "static"}
        isAnimating={streaming}
        rehypePlugins={REHYPE_PLUGINS}
        remarkPlugins={REMARK_PLUGINS}
        urlTransform={urlTransform}
        components={COMPONENTS}
        controls={false}
        linkSafety={{ enabled: false }}
        className="flex flex-col gap-md whitespace-normal"
      >
        {text}
      </Streamdown>
    </div>
  );
}
