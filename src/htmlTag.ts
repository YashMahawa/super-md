interface HtmlAttribute {
  raw: string;
  start: number;
  end: number;
  quoted: boolean;
}

export const HTML_IMAGE = /<img(?=[\s/>])/i;

export interface ScannedHtmlTag {
  name: string;
  closing: boolean;
  end: number;
  attrs: Map<string, HtmlAttribute>;
}

export function decodeHtmlAttr(value: string): string {
  if (!value.includes("&")) return value;
  return value.replace(/&(?:(amp|lt|gt|quot|apos)|#(\d{1,7})|#x([0-9a-f]{1,6}));/gi, (full, named?: string, dec?: string, hex?: string) => {
    if (named) {
      switch (named.toLowerCase()) {
        case "amp": return "&";
        case "lt": return "<";
        case "gt": return ">";
        case "quot": return '"';
        case "apos": return "'";
      }
    }
    const code = dec ? Number.parseInt(dec, 10) : hex ? Number.parseInt(hex, 16) : NaN;
    return Number.isInteger(code) && code > 0 && code <= 0x10ffff && (code < 0xd800 || code > 0xdfff)
      ? String.fromCodePoint(code)
      : full;
  });
}

export function scanHtmlTag(input: string, start: number): ScannedHtmlTag | null {
  if (input[start] !== "<") return null;
  let pos = start + 1;
  let closing = false;
  if (input[pos] === "/") {
    closing = true;
    pos++;
  }
  const nameStart = pos;
  if (pos >= input.length || !/[A-Za-z]/.test(input[pos])) return null;
  pos++;
  while (pos < input.length && /[A-Za-z0-9-]/.test(input[pos])) pos++;
  const name = input.slice(nameStart, pos).toLowerCase();
  const attrs = new Map<string, HtmlAttribute>();
  if (closing) {
    while (pos < input.length && /\s/.test(input[pos])) pos++;
    return input[pos] === ">" ? { name, closing: true, end: pos + 1, attrs } : null;
  }
  if (pos < input.length && !/[\s/>]/.test(input[pos])) return null;
  while (pos < input.length) {
    while (pos < input.length && /\s/.test(input[pos])) pos++;
    if (pos >= input.length) return null;
    if (input[pos] === ">") return { name, closing: false, end: pos + 1, attrs };
    if (input[pos] === "/" && input[pos + 1] === ">") return { name, closing: false, end: pos + 2, attrs };
    if (input[pos] === "/") { pos++; continue; }
    const attrStart = pos;
    while (pos < input.length && /[A-Za-z0-9_.:-]/.test(input[pos])) pos++;
    if (pos === attrStart || !/[A-Za-z_:]/.test(input[attrStart])) return null;
    const attrName = input.slice(attrStart, pos).toLowerCase();
    while (pos < input.length && /\s/.test(input[pos])) pos++;
    let attribute = { raw: "", start: pos, end: pos, quoted: false };
    if (input[pos] === "=") {
      pos++;
      while (pos < input.length && /\s/.test(input[pos])) pos++;
      if (pos >= input.length) return null;
      const quote = input[pos];
      if (quote === '"' || quote === "'") {
        const closeIdx = input.indexOf(quote, pos + 1);
        if (closeIdx < 0) return null;
        attribute = { raw: input.slice(pos + 1, closeIdx), start: pos + 1, end: closeIdx, quoted: true };
        pos = closeIdx + 1;
      } else {
        const valStart = pos;
        while (pos < input.length && !/[\s"'=<>`]/.test(input[pos]) && !(input[pos] === "/" && input[pos + 1] === ">")) pos++;
        if (pos === valStart) return null;
        attribute = { raw: input.slice(valStart, pos), start: valStart, end: pos, quoted: false };
      }
    }
    if (!attrs.has(attrName)) attrs.set(attrName, attribute);
  }
  return null;
}
