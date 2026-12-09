import "katex/dist/katex.min.css";
import { type ComponentProps, type ComponentType, isValidElement, type ReactElement, type ReactNode, useState } from "react";
import rehypeKatex from "rehype-katex";
import remarkMath from "remark-math";
import { type DefaultComponents, defaultRehypePlugins, defaultRemarkPlugins, defaultUrlTransform, Streamdown } from "streamdown";
import { cn } from "../../kit";
import { ALERT_CLASS_PREFIX, ALERT_KINDS, type AlertKind, alertKindOf, remarkAlerts } from "./alerts";
import { CodeFence, MarkdownDepth, type MarkdownTrust, MarkdownTrustContext } from "./CodeFence";
import { FileBadge, parseFileRef } from "./FileBadge";
import { remarkInlineMath } from "./inlineMath";
import { LinkBadge } from "./LinkBadge";
import { LocalImage, type LocalImageScope, LocalImageScopeContext } from "./LocalImage";
import { classifyLink, isBareLink } from "./linkBadgeModel";
import { classifyImageSrc, isAllowedLink, isPublicImageUrl, isSafeHttpsUrl } from "./urlPolicy";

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

// `$$` goes through remark-math; `$...$` through our own step, which keeps `$100` and `$HOME` as text.
const MATH_AND_ALERTS = [[remarkMath, { singleDollarTextMath: false }], remarkInlineMath, remarkAlerts] as const;

type RemarkPlugins = NonNullable<React.ComponentProps<typeof Streamdown>["remarkPlugins"]>;

const TRUSTED_REMARK_PLUGINS = [...Object.values(defaultRemarkPlugins), ...MATH_AND_ALERTS, remarkLocalImages] as RemarkPlugins;

// Untrusted text (a memory entry written by an agent) never loads anything: every image becomes its alt text here,
// before the local-image wrapping or any renderer could see it, so no <img> exists whatever the sanitizer allows.
function replaceImages(node: MdNode & { alt?: string | null }): void {
  // A leaf must not gain an empty `children` key: mdast-to-hast reads it as a parent.
  if (!node.children) return;
  node.children = node.children.map((child: MdNode & { alt?: string | null }) => {
    if (child.type === "image") return { type: "text", value: `[image: ${child.alt || "no description"}]` };
    replaceImages(child);
    return child;
  });
}

const remarkNoImages = () => (tree: MdNode) => replaceImages(tree);

const UNTRUSTED_REMARK_PLUGINS = [...Object.values(defaultRemarkPlugins), ...MATH_AND_ALERTS, remarkNoImages] as RemarkPlugins;

const trustedUrlTransform: NonNullable<React.ComponentProps<typeof Streamdown>["urlTransform"]> = (url, key, node) =>
  url.startsWith(LOCAL_SCHEME) ? url : defaultUrlTransform(url, key, node);

// Raw HTML stays off: there is no rehype-raw, so markup in a message is shown as text, never built into DOM.
// Sanitize keeps its defaults plus the private scheme above on `src`. Harden takes origins or "*" as prefixes, not
// bare schemes, so it blocks by protocol (never javascript, data, file or vbscript) and the prefix lists of
// urlPolicy.ts are enforced again where the element is drawn.
type Schema = { protocols?: { src?: string[] }; attributes?: Record<string, unknown[]> };
const [sanitizePlugin, sanitizeSchema] = defaultRehypePlugins.sanitize as [unknown, Schema];
const [hardenPlugin] = defaultRehypePlugins.harden as [unknown, unknown];

/** The sanitize schema plus what the extensions need: the private image scheme, and the classes that mark an alert and a math node. */
const SCHEMA = {
  ...sanitizeSchema,
  protocols: { ...sanitizeSchema.protocols, src: [...(sanitizeSchema.protocols?.src ?? []), "fugue-local"] },
  attributes: {
    ...sanitizeSchema.attributes,
    blockquote: [...(sanitizeSchema.attributes?.blockquote ?? []), ["className", ...ALERT_KINDS.map((kind) => ALERT_CLASS_PREFIX + kind)]],
    code: [...(sanitizeSchema.attributes?.code ?? []), ["className", "math-inline", "math-display"]],
  },
};

// KaTeX runs after sanitize on purpose: its markup (spans with inline sizes, MathML) is generated here from the TeX
// source, never taken from the message, and sanitize would strip it. `trust` stays off so `\href` and `\url` are inert.
const REHYPE_PLUGINS = [
  [sanitizePlugin, SCHEMA],
  [
    hardenPlugin,
    { allowedLinkPrefixes: ["*"], allowedImagePrefixes: ["*"], allowedProtocols: ["https:", "http:", "mailto:", LOCAL_SCHEME], allowDataImages: false },
  ],
  [rehypeKatex, { throwOnError: false, strict: "ignore", trust: false, errorColor: "currentColor" }],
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

const ALERTS: Record<AlertKind, { label: string; tone: string }> = {
  note: { label: "Note", tone: "border-status-info bg-tone-info-bg text-tone-info-fg" },
  tip: { label: "Tip", tone: "border-status-success bg-tone-success-bg text-tone-success-fg" },
  important: { label: "Important", tone: "border-palette-violet bg-tone-violet-bg text-tone-violet-fg" },
  warning: { label: "Warning", tone: "border-status-warning bg-tone-warning-bg text-tone-warning-fg" },
  caution: { label: "Caution", tone: "border-status-danger bg-tone-danger-bg text-tone-danger-fg" },
};

function Blockquote({ children, className }: ComponentProps<"blockquote">) {
  const kind = alertKindOf(className);
  if (kind) {
    const alert = ALERTS[kind];
    return (
      <blockquote data-part="alert" data-alert={kind} className={cn("m-0 flex flex-col gap-xs rounded-md border-s-2 px-lg py-md text-prose", alert.tone)}>
        <span className="text-label font-medium">{alert.label}</span>
        <div className="flex flex-col gap-xs text-fg">{children}</div>
      </blockquote>
    );
  }
  return (
    <blockquote className={cn("m-0 flex flex-col gap-xs border-s-2 border-border-subtle ps-xl text-prose text-fg-muted", className)}>{children}</blockquote>
  );
}

/** GFM task list item: the read-only native box, coloured with the action token. */
function TaskCheckbox({ checked, type }: ComponentProps<"input">) {
  if (type !== "checkbox") return null;
  return (
    <input
      type="checkbox"
      checked={Boolean(checked)}
      disabled
      readOnly
      data-part="task-checkbox"
      className="me-md size-4 translate-y-[3px] accent-[var(--action)]"
    />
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
  const badge = isBareLink(props.children, href) ? classifyLink(href) : undefined;
  if (badge) return <LinkBadge href={href} badge={badge} />;
  return (
    <a href={href} target="_blank" rel="noopener noreferrer" title={href} className="text-action underline underline-offset-2">
      {props.children}
    </a>
  );
}

/** An untrusted link is clickable only for a public https address (the main process opens it in the system browser); anything else is plain text. */
function SafeLink(props: ComponentProps<"a">) {
  const href = props.href;
  if (typeof href !== "string" || !isSafeHttpsUrl(href)) return <span className="text-fg-muted">{props.children}</span>;
  const badge = isBareLink(props.children, href) ? classifyLink(href) : undefined;
  if (badge) return <LinkBadge href={href} badge={badge} />;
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

const COMMON_COMPONENTS: Partial<DefaultComponents> & {
  em: ComponentType<ComponentProps<"em">>;
  del: ComponentType<ComponentProps<"del">>;
  input: ComponentType<ComponentProps<"input">>;
} = {
  p: Paragraph,
  ul: UnorderedList,
  ol: OrderedList,
  li: ListItem,
  blockquote: Blockquote,
  input: TaskCheckbox,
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
  pre: Pre,
  code: InlineCode,
  h1: (p) => <Heading depth={1}>{p.children}</Heading>,
  h2: (p) => <Heading depth={2}>{p.children}</Heading>,
  h3: (p) => <Heading depth={3}>{p.children}</Heading>,
  h4: (p) => <Heading depth={4}>{p.children}</Heading>,
  h5: (p) => <Heading depth={5}>{p.children}</Heading>,
  h6: (p) => <Heading depth={6}>{p.children}</Heading>,
};

const TRUSTED_COMPONENTS = { ...COMMON_COMPONENTS, a: Link, img: MessageImage };

const UNTRUSTED_COMPONENTS = { ...COMMON_COMPONENTS, a: SafeLink };

export interface MarkdownViewProps {
  readonly text: string;
  /**
   * `trusted`: text this app or the user's own session produced: remote images, local file previews and http links.
   * `untrusted`: text another party wrote and that lives on (a memory entry): no image, no local file, https links only.
   * Both draw the same components, with highlighted code fences and math; raw HTML is text in both.
   */
  readonly trust: MarkdownTrust;
  readonly streaming?: boolean;
  readonly depth?: number;
  /** Where a trusted message's local image paths are read from; none outside a transcript. */
  readonly localImageScope?: LocalImageScope;
}

/**
 * Markdown through Streamdown: it splits into blocks and re-parses only the one still being written.
 * Links open in the system browser through the window-open handler of the main process; there are no
 * plugins of its own: math, alerts and task lists are set up above, and fenced code goes to our own code block,
 * which previews `markdown` (one level deep, see `depth`) and `mermaid` fences.
 */
export function MarkdownView({ text, trust, streaming = false, depth = 0, localImageScope }: MarkdownViewProps) {
  const trusted = trust === "trusted";
  return (
    <MarkdownTrustContext.Provider value={trust}>
      <LocalImageScopeContext.Provider value={localImageScope ?? null}>
        <MarkdownDepth.Provider value={depth}>
          <div data-part="markdown" className="min-w-0 text-prose text-fg">
            <Streamdown
              mode={streaming ? "streaming" : "static"}
              isAnimating={streaming}
              rehypePlugins={REHYPE_PLUGINS}
              remarkPlugins={trusted ? TRUSTED_REMARK_PLUGINS : UNTRUSTED_REMARK_PLUGINS}
              urlTransform={trusted ? trustedUrlTransform : defaultUrlTransform}
              components={trusted ? TRUSTED_COMPONENTS : UNTRUSTED_COMPONENTS}
              controls={false}
              linkSafety={{ enabled: false }}
              className="flex flex-col gap-md whitespace-normal"
            >
              {text}
            </Streamdown>
          </div>
        </MarkdownDepth.Provider>
      </LocalImageScopeContext.Provider>
    </MarkdownTrustContext.Provider>
  );
}
