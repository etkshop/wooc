export function folderName(raw: string): string {
  return raw.replace(/&([A-Za-z0-9+,]*)-/g, (original, encoded: string) => {
    if (!encoded) return "&";
    try {
      const base = encoded.replace(/,/g, "/");
      const bytes = atob(base.padEnd(Math.ceil(base.length / 4) * 4, "="));
      if (bytes.length % 2) return original;
      let result = "";
      for (let i = 0; i < bytes.length; i += 2)
        result += String.fromCharCode(bytes.charCodeAt(i) * 256 + bytes.charCodeAt(i + 1));
      return result;
    } catch { return original; }
  });
}
