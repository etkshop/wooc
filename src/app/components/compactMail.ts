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

/** Builds the isolated compact HTML document styles without touching the original email. */
export function compactMailStyle(
  light: boolean,
  hideQuotes: boolean,
  hideSignatures: boolean,
): string {
  const rules: string[] = [];
  if (hideQuotes) rules.push(`${COMPACT_QUOTE_SELECTORS.join(",")}{display:none!important}`);
  if (hideSignatures) rules.push(`${COMPACT_SIGNATURE_SELECTORS.join(",")}{display:none!important}`);
  return (
    `<style>${rules.join("")}` +
    `html,body{color-scheme:${light ? "light" : "dark"};background:${light ? "#ffffff" : "#111216"}!important;` +
    `color:${light ? "#282b39" : "#d4d4d8"}!important;margin:0;padding:0;font:15px/1.85 system-ui,sans-serif;}` +
    `body *:not(img):not(svg):not(path){background-color:transparent!important;color:inherit!important;}` +
    `a,a *{color:${light ? "#485bc9" : "#93b4ff"}!important;}` +
    `img{max-width:100%;height:auto;}` +
    `table{max-width:100%!important;overflow-wrap:anywhere;}` +
    `body{overflow-wrap:anywhere;display:flow-root;}` +
    `html,body{overflow:visible!important;height:auto!important;max-height:none!important;}` +
    `html{overflow:hidden!important;}` +
    `body *:not(img):not(svg):not(path){overflow-y:visible!important;max-height:none!important;}` +
    `td,th{max-width:100%;overflow-wrap:anywhere;}` +
    `td,th{border-color:${light ? "#dce0e8" : "#52525b"}!important;}` +
    `pre{white-space:pre-wrap;overflow-wrap:anywhere;}` +
    `</style>`
  );
}

export const COMPACT_HTML_CSP =
  "<meta http-equiv=\"Content-Security-Policy\" content=\"default-src 'none'; script-src 'none'; style-src 'unsafe-inline'; img-src data:; form-action 'none'; base-uri 'none'\">";
