const BLOCKED = new Set(["script","style","iframe","object","embed","form","meta","link","base","svg","math","template","noscript"]);
const ALLOWED = new Set(["p","div","br","span","b","strong","i","em","u","s","strike","del","ins","ul","ol","li","a","blockquote","pre","code","img","table","thead","tbody","tfoot","tr","td","th","hr","h1","h2","h3","h4","h5","h6","font","center","sub","sup"]);
const ALLOWED_ATTRS = new Set(["href","src","alt","title","style","colspan","rowspan","width","height","target","rel","align","color","size","face"]);

function safeUrl(value: string, image: boolean): boolean {
  const v = value.trim().toLowerCase().replace(/[\u0000-\u0020]+/g, "");
  if (!v) return false;
  if (v.startsWith("javascript:") || v.startsWith("vbscript:") || v.startsWith("data:text/html")) return false;
  if (image) return v.startsWith("http://") || v.startsWith("https://") || v.startsWith("cid:") || v.startsWith("data:image/");
  return v.startsWith("http://") || v.startsWith("https://") || v.startsWith("mailto:") || v.startsWith("tel:") || v.startsWith("#") || v.startsWith("/");
}

export function sanitizeHtml(input: string): string {
  if (typeof document === "undefined") return input;
  const doc = new DOMParser().parseFromString(`<body>${input ?? ""}</body>`, "text/html");
  const walk = (node: Element) => {
    for (const child of Array.from(node.children)) {
      const tag = child.tagName.toLowerCase();
      if (BLOCKED.has(tag)) {
        child.remove();
        continue;
      }
      if (!ALLOWED.has(tag)) {
        walk(child);
        while (child.firstChild) child.parentNode?.insertBefore(child.firstChild, child);
        child.remove();
        continue;
      }
      for (const attr of Array.from(child.attributes)) {
        const name = attr.name.toLowerCase();
        const value = attr.value;
        if (name.startsWith("on") || name === "srcdoc" || name === "formaction" || !ALLOWED_ATTRS.has(name)) {
          child.removeAttribute(attr.name);
          continue;
        }
        if (name === "href" && !safeUrl(value, false)) child.removeAttribute(attr.name);
        if (name === "src" && !safeUrl(value, true)) child.removeAttribute(attr.name);
        if (name === "style") {
          const low = value.toLowerCase();
          if (low.includes("expression(") || low.includes("javascript:") || low.includes("@import") || /url\s*\(\s*['"]?\s*(?!data:image\/)/.test(low)) {
            child.removeAttribute(attr.name);
          }
        }
      }
      if (tag === "a") {
        child.setAttribute("target", "_blank");
        child.setAttribute("rel", "noopener noreferrer");
      }
      if (tag === "img") {
        child.setAttribute("loading", "lazy");
      }
      walk(child as Element);
    }
  };
  walk(doc.body);
  return doc.body.innerHTML;
}

export function escapeHtml(value: string): string {
  return (value ?? "")
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;")
    .replace(/"/g, "&quot;");
}

export function textToHtml(value: string): string {
  return escapeHtml(value ?? "").replace(/\r?\n/g, "<br>");
}

export function htmlToText(html: string): string {
  if (typeof document === "undefined") {
    return (html ?? "")
      .replace(/<br\s*\/?>/gi, "\n")
      .replace(/<\/(p|div|li|tr|h[1-6]|blockquote)>/gi, "\n")
      .replace(/<[^>]+>/g, "")
      .replace(/&nbsp;/g, " ")
      .replace(/&amp;/g, "&")
      .replace(/&lt;/g, "<")
      .replace(/&gt;/g, ">")
      .replace(/&quot;/g, '"')
      .replace(/\n{3,}/g, "\n\n")
      .trim();
  }
  const doc = new DOMParser().parseFromString(`<body>${sanitizeHtml(html)}</body>`, "text/html");
  return (doc.body.textContent ?? "")
    .replace(/\u00a0/g, " ")
    .replace(/\n{3,}/g, "\n\n")
    .trim();
}

export function appendSignatureHtml(bodyHtml: string, signatureHtml: string): string {
  const body = sanitizeHtml(bodyHtml);
  const sig = signatureHtml.trim();
  if (!sig) return body;
  return `${body}<div class="barabachka-signature" data-barabachka-signature="true"><br>-- <br>${sanitizeHtml(sig)}</div>`;
}

export function appendSignatureText(body: string, signatureText: string): string {
  const sig = signatureText.trim();
  if (!sig) return body;
  if (body.trimEnd().endsWith(sig)) return body;
  return `${body.trimEnd()}\n\n-- \n${sig}`;
}

export function splitAddresses(value: string): string[] {
  return Array.from(new Set(value.split(/[;,]/).map(v => v.trim()).filter(Boolean)));
}

export function validEmail(value: string): boolean {
  const v = value.trim();
  if (!v || v.length > 254 || /[\r\n<>]/.test(v)) return false;
  return /^[^\s@]+@[^\s@]+\.[^\s@]+$/.test(v);
}

export function applyTemplateVariables(text: string, vars: Record<string, string | undefined | null>): string {
  return (text ?? "").replace(/\{\{\s*([a-zA-Z0-9_]+)\s*\}\}/g, (_m, key: string) => {
    const value = vars[key];
    return typeof value === "string" && value.trim() ? value.trim() : "";
  });
}

export function stripUnknownTemplateVariables(text: string): string {
  return applyTemplateVariables(text, {});
}
