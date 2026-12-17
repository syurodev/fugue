import { type Extension, StateEffect } from "@codemirror/state";
import { Decoration, type DecorationSet, EditorView, hoverTooltip, keymap, ViewPlugin, type ViewUpdate } from "@codemirror/view";
import { type TemplateDescription, type TemplateVariables, templateRefs } from "../templateRefs";

/** Dispatched when the owner's answers changed (another environment was chosen): the references are described again. */
export const refreshTemplate = StateEffect.define<null>();

// The lock is a static string the HTML parser turns into SVG elements, so no namespace URL is spelled out in the kit.
const LOCK =
  '<svg class="cm-tpl-lock" viewBox="0 0 24 24" aria-hidden="true"><rect x="3" y="11" width="18" height="11" rx="2" ry="2"></rect><path d="M7 11V7a5 5 0 0 1 10 0v4"></path></svg>';

function lockIcon(): Element {
  const holder = document.createElement("template");
  holder.innerHTML = LOCK;
  return holder.content.firstElementChild as Element;
}

/** The hover card of one reference: a lock before the name of a secret variable, the owner's words otherwise. */
export function tooltipDom(described: TemplateDescription): HTMLElement {
  const dom = document.createElement("div");
  dom.className = "cm-tpl-tip";
  dom.dataset.tone = described.tone;
  if (described.tone === "secret") dom.append(lockIcon());
  const text = document.createElement("span");
  text.textContent = described.hover;
  dom.append(text);
  return dom;
}

function build(view: EditorView, get: () => TemplateVariables | undefined): DecorationSet {
  const variables = get();
  if (!variables) return Decoration.none;
  const marks = [];
  for (const range of view.visibleRanges) {
    for (const ref of templateRefs(view.state.sliceDoc(range.from, range.to))) {
      const { tone, hover } = variables.describe(ref.name);
      marks.push(
        Decoration.mark({ class: `cm-tpl cm-tpl-${tone}`, attributes: { "data-variable": ref.name, "data-tone": tone, "data-hover": hover } }).range(
          range.from + ref.from,
          range.from + ref.to,
        ),
      );
    }
  }
  return Decoration.set(marks, true);
}

const theme = EditorView.theme({
  ".cm-tpl": { borderRadius: "var(--radius-sm)", padding: "0 1px" },
  ".cm-tpl-plain": { backgroundColor: "var(--tone-info-bg)", color: "var(--tone-info-fg)" },
  ".cm-tpl-secret": { backgroundColor: "var(--tone-violet-bg)", color: "var(--tone-violet-fg)", borderBottom: "1px dotted currentColor" },
  ".cm-tpl-missing": {
    backgroundColor: "var(--tone-danger-bg)",
    color: "var(--tone-danger-fg)",
    textDecoration: "underline wavy",
    textUnderlineOffset: "3px",
  },
  ".cm-tpl-tip": {
    display: "flex",
    alignItems: "center",
    gap: "var(--space-xs)",
    padding: "var(--space-xs) var(--space-sm)",
    fontFamily: "var(--font-mono)",
    fontSize: "var(--text-code-small)",
    color: "var(--fg)",
  },
  ".cm-tpl-lock": {
    width: "var(--icon-sm)",
    height: "var(--icon-sm)",
    fill: "none",
    stroke: "currentColor",
    strokeWidth: "1.5",
    strokeLinecap: "round",
    strokeLinejoin: "round",
  },
});

/**
 * Colours `{{name}}` references by what the owner says they are and describes them on hover. `get` is read on every pass, so a restored
 * snapshot never calls the previous owner's closure; a `refreshTemplate` effect makes the editor ask again.
 */
export function templateExtensions(get: () => TemplateVariables | undefined): Extension[] {
  const plugin = ViewPlugin.fromClass(
    class {
      decorations: DecorationSet;
      constructor(view: EditorView) {
        this.decorations = build(view, get);
      }
      update(update: ViewUpdate) {
        if (update.docChanged || update.viewportChanged || update.transactions.some((tr) => tr.effects.some((e) => e.is(refreshTemplate)))) {
          this.decorations = build(update.view, get);
        }
      }
    },
    { decorations: (v) => v.decorations },
  );
  const hover = hoverTooltip((view, pos) => {
    const variables = get();
    if (!variables) return null;
    const line = view.state.doc.lineAt(pos);
    const ref = templateRefs(line.text).find((r) => pos >= line.from + r.from && pos <= line.from + r.to);
    if (!ref) return null;
    const described = variables.describe(ref.name);
    return {
      pos: line.from + ref.from,
      end: line.from + ref.to,
      above: true,
      create: () => ({ dom: tooltipDom(described) }),
    };
  });
  return [plugin, hover, theme];
}

/** Ctrl or Cmd with Enter runs `run` instead of inserting a line; it sits before the default keymap. */
export function modEnterKeymap(run: () => void): Extension {
  return keymap.of([
    {
      key: "Mod-Enter",
      preventDefault: true,
      run: () => {
        run();
        return true;
      },
    },
  ]);
}
