const BAD = /[<>:"|?*\u0000-\u001f]/g;

export function sanitizeFileName(name: string): string {
  const cleaned = name.replace(BAD, "_").replace(/[\\/]/g, "_").replace(/^\.+/, "").trim();
  return cleaned.slice(0, 200);
}

function fromContentDisposition(cd: string): string | null {
  const star = /filename\*\s*=\s*([^']*)'[^']*'([^;]+)/i.exec(cd);
  if (star?.[2]) {
    try {
      return decodeURIComponent(star[2].trim());
    } catch {
      /* fall through */
    }
  }
  const plain = /filename\s*=\s*(?:"([^"]+)"|([^;]+))/i.exec(cd);
  const v = plain?.[1] ?? plain?.[2];
  return v ? v.trim() : null;
}

/**
 * Pick a file name: browser-provided name (basename of path) first, then
 * Content-Disposition, then the last URL path segment. Returns undefined if none.
 */
export function deriveFileName(opts: { filename?: string; url: string; contentDisposition?: string }): string | undefined {
  const fromBrowser = opts.filename ? opts.filename.split(/[\\/]/).pop() : undefined;
  if (fromBrowser) {
    const s = sanitizeFileName(fromBrowser);
    if (s) return s;
  }
  if (opts.contentDisposition) {
    const cd = fromContentDisposition(opts.contentDisposition);
    const s = cd && sanitizeFileName(cd);
    if (s) return s;
  }
  try {
    const seg = new URL(opts.url).pathname.split("/").filter(Boolean).pop();
    if (seg) {
      let d = seg;
      try {
        d = decodeURIComponent(seg);
      } catch {
        /* keep */
      }
      const s = sanitizeFileName(d);
      if (s) return s;
    }
  } catch {
    /* ignore */
  }
  return undefined;
}
