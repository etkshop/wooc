export const COMPACT_QUOTE_SELECTORS = [
  "blockquote",
  "blockquote[type='cite']",
  "blockquote[type=\"cite\"]",
  ".gmail_quote",
  ".gmail_quote_container",
  ".gmail_extra",
  ".yahoo_quoted",
  ".moz-cite-prefix",
  ".moz-forward-container",
  "blockquote[data-mce-style]",
  ".yandex_quote",
  ".yandex-quote",
  ".yandex_quote_container",
  ".mailru-quote",
  ".mailru_quote",
  ".mailru-quote-container",
  ".js-helper-quote",
  "#divRplyFwdMsg",
  "#divRplyFwdMsg ~ *",
  "#appendonsend",
  "#appendonsend ~ *",
  "#mail-editor-reference-message-container",
  ".OutlookMessageHeader",
  ".outlook_quote",
  ".outlook-QuoteHeader",
  ".ms-outlook-mobile-reference-message",
  "[class*='outlook'][class*='quote']",
];

export const COMPACT_SIGNATURE_SELECTORS = [
  ".moz-signature",
  ".gmail_signature",
  ".gmail_signature_prefix",
  "[data-smartmail='gmail_signature']",
  "[data-smartmail=\"gmail_signature\"]",
  "#Signature",
  ".yandex-signature",
  ".yandex_signature",
  ".mailru-signature",
  ".mailru_signature",
  ".signature",
  "[data-barabachka-signature='true']",
  "[data-barabachka-signature=\"true\"]",
  ".outlook_signature",
  ".ms-outlook-mobile-signature",
];

const styleCache = new Map<string, string>();

/** Builds the isolated compact HTML document styles without touching the original email. */
export function compactMailStyle(
  light: boolean,
  hideQuotes: boolean,
  hideSignatures: boolean,
): string {
  const key = `${light ? "1" : "0"}|${hideQuotes ? "1" : "0"}|${hideSignatures ? "1" : "0"}`;
  const cached = styleCache.get(key);
  if (cached !== undefined) return cached;
  const rules: string[] = [];
  if (hideQuotes) rules.push(`${COMPACT_QUOTE_SELECTORS.join(",")}{display:none!important}`);
  if (hideSignatures) rules.push(`${COMPACT_SIGNATURE_SELECTORS.join(",")}{display:none!important}`);
  const style =
    `<style>${rules.join("")}` +
    `html,body{color-scheme:${light ? "light" : "dark"};background:transparent!important;` +
    `color:${light ? "#282b39" : "#d4d4d8"}!important;margin:0;padding:0;font:15px/1.85 system-ui,sans-serif;}` +
    `body *:not(img):not(svg):not(path){background-color:transparent!important;color:inherit!important;}` +
    `a,a *{color:${light ? "#485bc9" : "#93b4ff"}!important;}` +
    `img{max-width:100%;height:auto;}` +
    `table{max-width:100%!important;overflow-wrap:anywhere;}` +
    `body{overflow-wrap:anywhere;display:flow-root;}` +
    `html,body{overflow:visible!important;height:auto!important;max-height:none!important;}` +
    `html{overflow:hidden!important;}` +
    `body *:not(img):not(svg):not(path){overflow:visible!important;max-height:none!important;}` +
    `body :is(div,section,article,main,pre,blockquote)[style*="overflow"]{height:auto!important;}` +
    `td,th{max-width:100%;overflow-wrap:anywhere;}` +
    `td,th{border-color:${light ? "#dce0e8" : "#52525b"}!important;}` +
    `pre{white-space:pre-wrap;overflow-wrap:anywhere;}` +
    `</style>`;
  styleCache.set(key, style);
  return style;
}

const documentCache = new Map<string, { variants: Map<string, string> }>();
const MAX_DOCUMENT_CACHE_CHARS = 4_000_000;

/** Caches the complete sandboxed document for unchanged HTML without altering CSP. */
export function compactMailDocument(
  html: string,
  light: boolean,
  hideQuotes: boolean,
  hideSignatures: boolean,
): string {
  const variantKey = `${light ? "1" : "0"}|${hideQuotes ? "1" : "0"}|${hideSignatures ? "1" : "0"}`;
  let entry = documentCache.get(html);
  if (entry) {
    documentCache.delete(html);
    const cached = entry.variants.get(variantKey);
    if (cached !== undefined) {
      documentCache.set(html, entry);
      return cached;
    }
  } else {
    entry = { variants: new Map() };
  }
  const doc = COMPACT_HTML_CSP + html + compactMailStyle(light, hideQuotes, hideSignatures);
  if(html.length+doc.length>MAX_DOCUMENT_CACHE_CHARS)return doc;
  entry.variants.set(variantKey, doc);
  documentCache.set(html, entry);
  while (documentCache.size > 24 || totalDocumentChars() > MAX_DOCUMENT_CACHE_CHARS) {
    const oldest = documentCache.keys().next().value;
    if (oldest === undefined) break;
    documentCache.delete(oldest);
  }
  return doc;
}

function totalDocumentChars(): number {
  let total = 0;
  for (const [html, entry] of documentCache) {
    total += html.length;
    for (const doc of entry.variants.values()) total += doc.length;
  }
  return total;
}

export const COMPACT_HTML_CSP =
  "<meta http-equiv=\"Content-Security-Policy\" content=\"default-src 'none'; script-src 'none'; style-src 'unsafe-inline'; img-src data:; form-action 'none'; base-uri 'none'\">";
