import { htmlToPlainText, sanitizeHtml } from './content';

export interface EnexResource {
  md5: string;
  filename: string;
  mimeType: string;
  bytes: Uint8Array;
}

export interface EnexNote {
  title: string;
  contentHtml: string;
  contentPlain: string;
  sourceUrl: string | null;
  tags: string[];
  createdAt?: string;
  updatedAt?: string;
  resources: EnexResource[];
}

/**
 * Parses Evernote compact UTC timestamps (`YYYYMMDDTHHMMSSZ`) or ISO-8601 strings into normalized ISO UTC timestamps.
 */
export function parseEnexTimestamp(
  raw: string | null | undefined,
): string | undefined {
  const trimmed = raw?.trim();
  if (!trimmed) return undefined;

  const compactMatch = trimmed.match(
    /^(\d{4})(\d{2})(\d{2})T(\d{2})(\d{2})(\d{2})Z$/i,
  );
  if (compactMatch) {
    const year = Number(compactMatch[1]);
    const month = Number(compactMatch[2]);
    const day = Number(compactMatch[3]);
    const hour = Number(compactMatch[4]);
    const minute = Number(compactMatch[5]);
    const second = Number(compactMatch[6]);

    const date = new Date(Date.UTC(year, month - 1, day, hour, minute, second));
    if (
      Number.isNaN(date.getTime()) ||
      date.getUTCFullYear() !== year ||
      date.getUTCMonth() + 1 !== month ||
      date.getUTCDate() !== day ||
      date.getUTCHours() !== hour ||
      date.getUTCMinutes() !== minute ||
      date.getUTCSeconds() !== second
    ) {
      return undefined;
    }
    return date.toISOString();
  }

  const parsedMs = Date.parse(trimmed);
  if (Number.isNaN(parsedMs)) return undefined;
  return new Date(parsedMs).toISOString();
}

const MD5_S = [
  7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 5, 9, 14, 20, 5, 9,
  14, 20, 5, 9, 14, 20, 5, 9, 14, 20, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23,
  4, 11, 16, 23, 6, 10, 15, 21, 6, 10, 15, 21, 6, 10, 15, 21, 6, 10, 15, 21,
];

const MD5_K = Array.from({ length: 64 }, (_, i) =>
  Math.floor(Math.abs(Math.sin(i + 1)) * 0x100000000),
);

/**
 * Pure TypeScript RFC 1321 MD5 digest returning lowercase 32-char hex (used for Evernote `.enex` `<en-media hash>` matching).
 */
export function md5Hex(input: Uint8Array): string {
  const bitLen = input.length * 8;
  const paddedLen = (((input.length + 8) >> 6) + 1) * 64;
  const buf = new Uint8Array(paddedLen);
  buf.set(input);
  buf[input.length] = 0x80;

  const view = new DataView(buf.buffer);
  view.setUint32(paddedLen - 8, bitLen >>> 0, true);
  view.setUint32(paddedLen - 4, Math.floor(bitLen / 0x100000000) >>> 0, true);

  let a0 = 0x67452301;
  let b0 = 0xefcdab89;
  let c0 = 0x98badcfe;
  let d0 = 0x10325476;

  for (let offset = 0; offset < paddedLen; offset += 64) {
    const m = new Uint32Array(16);
    for (let i = 0; i < 16; i++) {
      m[i] = view.getUint32(offset + i * 4, true);
    }

    let a = a0;
    let b = b0;
    let c = c0;
    let d = d0;

    for (let i = 0; i < 64; i++) {
      let f = 0;
      let g = 0;
      if (i < 16) {
        f = (b & c) | (~b & d);
        g = i;
      } else if (i < 32) {
        f = (d & b) | (~d & c);
        g = (5 * i + 1) % 16;
      } else if (i < 48) {
        f = b ^ c ^ d;
        g = (3 * i + 5) % 16;
      } else {
        f = c ^ (b | ~d);
        g = (7 * i) % 16;
      }
      const sum = (a + f + MD5_K[i] + m[g]) >>> 0;
      const rot = ((sum << MD5_S[i]) | (sum >>> (32 - MD5_S[i]))) >>> 0;
      a = d;
      d = c;
      c = b;
      b = (b + rot) >>> 0;
    }

    a0 = (a0 + a) >>> 0;
    b0 = (b0 + b) >>> 0;
    c0 = (c0 + c) >>> 0;
    d0 = (d0 + d) >>> 0;
  }

  return [a0, b0, c0, d0]
    .map((word) => {
      let hex = '';
      for (let i = 0; i < 4; i++) {
        hex += ((word >>> (i * 8)) & 0xff).toString(16).padStart(2, '0');
      }
      return hex;
    })
    .join('');
}

function decodeBase64(b64: string): Uint8Array {
  const clean = b64.replace(/\s+/g, '');
  const binary = atob(clean);
  const bytes = new Uint8Array(binary.length);
  for (let i = 0; i < binary.length; i++) {
    bytes[i] = binary.charCodeAt(i);
  }
  return bytes;
}

/**
 * Parses an Evernote `.enex` XML export string into notes with embedded resources & tags.
 */
export function parseEnexXml(xmlText: string): EnexNote[] {
  const xmlDoc = new DOMParser().parseFromString(xmlText, 'application/xml');
  if (xmlDoc.querySelector('parsererror')) {
    throw new Error('ENEX XML 格式解析失敗');
  }

  const noteEls = Array.from(xmlDoc.querySelectorAll('en-export > note'));
  const results: EnexNote[] = [];

  for (const noteEl of noteEls) {
    const title =
      noteEl.querySelector(':scope > title')?.textContent?.trim() || '匯入的 Evernote 筆記';
    const sourceUrl =
      noteEl
        .querySelector(':scope > note-attributes > source-url')
        ?.textContent?.trim() || null;

    const tags = Array.from(noteEl.querySelectorAll(':scope > tag'))
      .map((el) => el.textContent?.trim() ?? '')
      .filter(Boolean);
    const createdAt = parseEnexTimestamp(
      noteEl.querySelector(':scope > created')?.textContent,
    );
    const updatedAt =
      parseEnexTimestamp(noteEl.querySelector(':scope > updated')?.textContent) ??
      createdAt;

    const resources: EnexResource[] = [];
    const resourceByMd5 = new Map<string, EnexResource>();

    for (const resEl of Array.from(noteEl.querySelectorAll(':scope > resource'))) {
      const b64 = resEl.querySelector(':scope > data')?.textContent ?? '';
      if (!b64.trim()) continue;
      const bytes = decodeBase64(b64);
      const md5 = md5Hex(bytes);
      const mimeType =
        resEl.querySelector(':scope > mime')?.textContent?.trim() ||
        'application/octet-stream';
      const ext = mimeType.split('/')[1]?.split('+')[0] || 'bin';
      const filename =
        resEl
          .querySelector(':scope > resource-attributes > file-name')
          ?.textContent?.trim() || `attachment.${ext}`;

      const res: EnexResource = { md5, filename, mimeType, bytes };
      resources.push(res);
      resourceByMd5.set(md5, res);
    }

    const rawContentCdata = (
      noteEl.querySelector(':scope > content')?.textContent ?? ''
    )
      .replace(/<en-todo\b([^>]*?)\s*\/>/gi, '<en-todo$1></en-todo>')
      .replace(/<en-media\b([^>]*?)\s*\/>/gi, '<en-media$1></en-media>');
    const contentDoc = new DOMParser().parseFromString(rawContentCdata, 'text/html');
    const enNote = contentDoc.querySelector('en-note') ?? contentDoc.body;

    // Replace <en-media> tags with placeholder `mynote-media://enex-pending/<md5>` images or attachment labels
    for (const media of Array.from(enNote.querySelectorAll('en-media'))) {
      const hash = (media.getAttribute('hash') ?? '').trim().toLowerCase();
      const typeAttr = (media.getAttribute('type') ?? '').trim().toLowerCase();
      const matched = resourceByMd5.get(hash);
      const isImage =
        typeAttr.startsWith('image/') ||
        Boolean(matched?.mimeType.startsWith('image/'));

      if (isImage && hash) {
        const img = contentDoc.createElement('img');
        img.setAttribute('src', `mynote-media://enex-pending/${hash}`);
        if (matched?.filename) img.setAttribute('alt', matched.filename);
        media.replaceWith(img);
      } else {
        const span = contentDoc.createElement('p');
        span.textContent = `📎 附件：${matched?.filename ?? '檔案'}`;
        media.replaceWith(span);
      }
    }

    // Convert Evernote <en-todo checked="true|false"/> to TipTap-friendly checkbox prefix
    for (const todo of Array.from(enNote.querySelectorAll('en-todo'))) {
      const checked = todo.getAttribute('checked') === 'true';
      todo.replaceWith(contentDoc.createTextNode(checked ? '☑ ' : '☐ '));
    }

    const contentHtml = sanitizeHtml(enNote.innerHTML);
    results.push({
      title,
      contentHtml,
      contentPlain: htmlToPlainText(contentHtml),
      sourceUrl,
      tags,
      createdAt,
      updatedAt,
      resources,
    });
  }

  return results;
}
