// rehype-katex parses KaTeX's HTML with `hast-util-from-html-isomorphic`, whose browser build goes through a DOM
// template; the page's CSP then reports every style attribute of the markup. The Parse5 build needs no DOM and
// builds the same tree, so the renderer aliases the isomorphic package to this file (electron.vite.config.ts).
export { fromHtml as fromHtmlIsomorphic } from "hast-util-from-html";
