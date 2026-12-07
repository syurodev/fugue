// Safe markdown for memory entries. Entry text is untrusted: an agent wrote it
// after reading files, tool output or the web, and it lives on into later
// sessions. So there is no raw HTML (the plugin list has no rehype-raw, so
// markup shows as text), no image is ever fetched (an image becomes its alt text,
// before rendering), and a link is clickable only for a public https address, which the
// main process opens in the system browser. The transcript's renderer allows
// remote images and local file previews, which an entry must not get.

import type { ComponentProps, ComponentType, ReactNode } from "react";
import { type DefaultComponents, defaultRehypePlugins, defaultRemarkPlugins, Streamdown } from "streamdown";
import { cn } from "../../../kit";
import { isSafeHttpsUrl } from "../../data";

const SANITIZE = defaultRehypePlugins.sanitize;
const HARDEN = defaultRehypePlugins.harden;
const REHYPE_PLUGINS = [SANITIZE, HARDEN] as NonNullable<ComponentProps<typeof Streamdown>["rehypePlugins"]>;

interface MdNode {
  type: string;
  alt?: string | null;
  value?: string;
  children?: MdNode[];
}

// An image becomes its alt text before anything is rendered, so no <img> exists to load a URL, whatever the sanitizer would allow.
function replaceImages(node: MdNode): void {
  node.children = node.children?.map((child) => {
    if (child.type === "image") return { type: "text", value: `[image: ${child.alt || "no description"}]` };
    replaceImages(child);
    return child;
  });
}

const remarkNoImages = () => (tree: MdNode) => replaceImages(tree);

const REMARK_PLUGINS = [...Object.values(defaultRemarkPlugins), remarkNoImages] as NonNullable<ComponentProps<typeof Streamdown>["remarkPlugins"]>;

const HEADING_CLASS: Readonly<Record<number, string>> = {
  1: "text-title font-medium text-fg",
  2: "text-title font-medium text-fg",
  3: "text-label text-fg",
  4: "text-label text-fg",
  5: "text-label text-fg-muted",
  6: "text-label text-fg-muted",
};

function Heading({ depth, children }: { readonly depth: 1 | 2 | 3 | 4 | 5 | 6; readonly children?: ReactNode }) {
  // An entry's own headings start below the slot's title level.
  const Tag = (["h3", "h3", "h3", "h4", "h5", "h6"] as const)[depth - 1] ?? "h6";
  return <Tag className={cn("m-0 mt-md first:mt-0", HEADING_CLASS[depth])}>{children}</Tag>;
}

/** A fenced block arrives as `<pre><code>`; it is drawn as plain text, with no highlighter and no preview. */
function Pre({ children }: ComponentProps<"pre">) {
  return <pre className="m-0 overflow-x-auto rounded-md bg-fill-soft p-md font-mono text-code-small text-fg">{children}</pre>;
}

function Code({ children, className }: ComponentProps<"code">) {
  // Inside a fence the class carries the language and the <pre> supplies the box.
  if (className?.startsWith("language-")) return <code className={className}>{children}</code>;
  return <code className="rounded-sm bg-fill-soft px-xs font-mono text-code-small text-fg">{children}</code>;
}

function Link({ href, children }: ComponentProps<"a">) {
  if (typeof href !== "string" || !isSafeHttpsUrl(href)) return <span className="text-fg-muted">{children}</span>;
  return (
    <a href={href} target="_blank" rel="noopener noreferrer" title={href} className="text-action underline underline-offset-2">
      {children}
    </a>
  );
}

const COMPONENTS: Partial<DefaultComponents> & { em: ComponentType<ComponentProps<"em">> } = {
  p: ({ children }) => <p className="m-0 text-prose text-fg">{children}</p>,
  ul: ({ children }) => <ul className="m-0 flex list-disc flex-col gap-xs pl-xxl text-prose text-fg">{children}</ul>,
  ol: ({ children }) => <ol className="m-0 flex list-decimal flex-col gap-xs pl-xxl text-prose text-fg">{children}</ol>,
  li: ({ children }) => <li className="text-prose text-fg [&>p:first-child]:inline">{children}</li>,
  blockquote: ({ children }) => (
    <blockquote className="m-0 flex flex-col gap-xs border-s-2 border-border-subtle ps-xl text-prose text-fg-muted">{children}</blockquote>
  ),
  hr: () => <hr className="my-md border-0 border-t border-border-subtle" />,
  table: ({ children }) => (
    <div className="w-full overflow-x-auto rounded-lg border border-border-subtle">
      <table className="w-full border-collapse text-start text-prose text-fg">{children}</table>
    </div>
  ),
  th: ({ children }) => (
    <th className="whitespace-nowrap border-b border-border-subtle bg-surface-raised px-lg py-md text-start font-medium text-fg">{children}</th>
  ),
  td: ({ children }) => <td className="px-lg py-md text-fg">{children}</td>,
  strong: ({ children }) => <strong className="font-semibold text-fg">{children}</strong>,
  em: ({ children }) => <em className="italic">{children}</em>,
  a: Link,
  pre: Pre,
  code: Code,
  h1: ({ children }) => <Heading depth={1}>{children}</Heading>,
  h2: ({ children }) => <Heading depth={2}>{children}</Heading>,
  h3: ({ children }) => <Heading depth={3}>{children}</Heading>,
  h4: ({ children }) => <Heading depth={4}>{children}</Heading>,
  h5: ({ children }) => <Heading depth={5}>{children}</Heading>,
  h6: ({ children }) => <Heading depth={6}>{children}</Heading>,
};

export function MemoryMarkdown({ text }: { readonly text: string }) {
  return (
    <div data-part="memory-markdown" className="min-w-0 text-prose text-fg">
      <Streamdown
        mode="static"
        rehypePlugins={REHYPE_PLUGINS}
        remarkPlugins={REMARK_PLUGINS}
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
