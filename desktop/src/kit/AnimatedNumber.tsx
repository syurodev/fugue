import NumberFlow from "@number-flow/react";

export interface AnimatedNumberProps {
  readonly value: number;
  /** Text after the digits, such as `%`, `k` or `M`. It rolls with them and stays out of the number format. */
  readonly suffix?: string;
  /** Most fraction digits shown; trailing zeros are dropped (`1.2M`, never `1.0M`). */
  readonly maximumFractionDigits?: number;
  readonly className?: string;
}

const sheets = new Map<string, CSSStyleSheet>();

/**
 * The library writes its layout rules into a `<style>` element inside each shadow root, which the page's
 * `style-src 'self'` blocks. A constructed stylesheet is set through the CSSOM, which the policy does not
 * govern, so the element's style text is adopted instead of being appended. Runs once, before the first
 * element is created; the version is pinned exactly, so the shape of `attachShadow` it wraps cannot drift.
 */
function adoptStylesUnderStrictCsp(): void {
  if (typeof customElements === "undefined" || typeof CSSStyleSheet === "undefined") return;
  const element = customElements.get("number-flow-react");
  if (!element) return;
  const attachShadow = element.prototype.attachShadow;
  element.prototype.attachShadow = function (this: HTMLElement, init: ShadowRootInit): ShadowRoot {
    const root = attachShadow.call(this, init) as ShadowRoot;
    const append = root.appendChild.bind(root);
    root.appendChild = <T extends Node>(node: T): T => {
      if (!(node instanceof HTMLStyleElement)) return append(node);
      const css = node.textContent ?? "";
      let sheet = sheets.get(css);
      if (!sheet) {
        sheet = new CSSStyleSheet();
        sheet.replaceSync(css);
        sheets.set(css, sheet);
      }
      root.adoptedStyleSheets = [...root.adoptedStyleSheets, sheet];
      return node;
    };
    return root;
  };
}

adoptStylesUnderStrictCsp();

/**
 * A number whose digits roll to a new value. Reduced motion is honored by the library itself (it reads
 * `prefers-reduced-motion` and swaps the number); the wrapper exists so the package is imported in one place.
 */
export function AnimatedNumber({ value, suffix, maximumFractionDigits = 0, className }: AnimatedNumberProps) {
  return <NumberFlow value={value} suffix={suffix} format={{ maximumFractionDigits }} locales="en-US" className={className} respectMotionPreference />;
}
