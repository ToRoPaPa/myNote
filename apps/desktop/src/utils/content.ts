import DOMPurify from 'dompurify';
import MarkdownIt from 'markdown-it';
import TurndownService from 'turndown';
import { gfm } from 'turndown-plugin-gfm';

const ALLOWED_TAGS = [
  'h1',
  'h2',
  'h3',
  'h4',
  'h5',
  'h6',
  'p',
  'br',
  'hr',
  'strong',
  'b',
  'em',
  'i',
  'u',
  's',
  'del',
  'mark',
  'span',
  'a',
  'ul',
  'ol',
  'li',
  'label',
  'input',
  'div',
  'blockquote',
  'pre',
  'code',
  'table',
  'thead',
  'tbody',
  'tr',
  'th',
  'td',
  'colgroup',
  'col',
  'img',
];

const ALLOWED_ATTR = [
  'href',
  'target',
  'rel',
  'src',
  'alt',
  'title',
  'class',
  'style',
  'type',
  'checked',
  'data-type',
  'data-checked',
  'colspan',
  'rowspan',
  'colwidth',
  'width',
  'height',
];

const mdParser = new MarkdownIt({
  html: true,
  linkify: true,
  breaks: true,
});

function createTurndown(): TurndownService {
  const td = new TurndownService({
    headingStyle: 'atx',
    codeBlockStyle: 'fenced',
    bulletListMarker: '-',
    emDelimiter: '*',
    strongDelimiter: '**',
  });

  td.use(gfm);

  // Preserve TipTap highlight <mark>
  td.addRule('highlightMark', {
    filter: 'mark',
    replacement(content) {
      return `==${content}==`;
    },
  });

  // Convert TipTap taskItem (<li data-type="taskItem" data-checked="true|false">)
  td.addRule('tiptapTaskItem', {
    filter(node) {
      return (
        node.nodeName === 'LI' &&
        (node as Element).getAttribute('data-type') === 'taskItem'
      );
    },
    replacement(content, node) {
      const el = node as Element;
      const checkedAttr = el.getAttribute('data-checked');
      const checkbox = el.querySelector('input[type="checkbox"]') as HTMLInputElement | null;
      const isChecked = checkedAttr === 'true' || Boolean(checkbox?.checked);
      const cleaned = content
        .replace(/^\n+/, '')
        .replace(/\n+$/, '')
        .replace(/\n/gm, '\n  ');
      return `- [${isChecked ? 'x' : ' '}] ${cleaned}\n`;
    },
  });

  return td;
}

const turndown = createTurndown();

/**
 * Sanitizes HTML content for safe TipTap editing and HTML preview rendering.
 */
export function sanitizeHtml(html: string): string {
  if (!html) return '';
  return DOMPurify.sanitize(html, {
    ALLOWED_TAGS,
    ALLOWED_ATTR,
    ALLOW_DATA_ATTR: false,
    ALLOWED_URI_REGEXP: /^(?:(?:https?|mailto|tel|mynote-media):|[^a-z]|[a-z+.-]+(?:[^a-z+.:-]|$))/i,
  });
}

/**
 * Sanitizes FTS5 search snippets allowing only `<mark>` tags.
 */
export function sanitizeSnippet(snippet: string): string {
  if (!snippet) return '';
  return DOMPurify.sanitize(snippet, {
    ALLOWED_TAGS: ['mark'],
    ALLOWED_ATTR: [],
  });
}

function parseCssColorRgb(raw: string): [number, number, number] | null {
  const s = raw.trim().toLowerCase();
  if (s === 'black') return [0, 0, 0];
  if (s === 'white') return [255, 255, 255];
  if (s === 'gray' || s === 'grey') return [128, 128, 128];

  const hex3 = s.match(/^#([0-9a-f]{3})$/i);
  if (hex3) {
    const [r, g, b] = hex3[1].split('').map((c) => Number.parseInt(c + c, 16));
    return [r, g, b];
  }
  const hex6 = s.match(/^#([0-9a-f]{6})$/i);
  if (hex6) {
    return [
      Number.parseInt(hex6[1].slice(0, 2), 16),
      Number.parseInt(hex6[1].slice(2, 4), 16),
      Number.parseInt(hex6[1].slice(4, 6), 16),
    ];
  }
  const rgb = s.match(
    /^rgba?\(\s*(\d{1,3})\s*[, ]\s*(\d{1,3})\s*[, ]\s*(\d{1,3})(?:\s*[,/]\s*[\d.]+%?)?\s*\)$/,
  );
  if (rgb) {
    return [
      Math.min(255, Number(rgb[1])),
      Math.min(255, Number(rgb[2])),
      Math.min(255, Number(rgb[3])),
    ];
  }
  return null;
}

function isAchromaticOrExtremeColor(raw: string): boolean {
  const rgb = parseCssColorRgb(raw);
  if (!rgb) return true;
  const [r, g, b] = rgb;
  const max = Math.max(r, g, b);
  const min = Math.min(r, g, b);
  return max - min < 28 || max < 45 || min > 225;
}

function isTerminalMarkBackground(raw: string): boolean {
  const s = raw.trim().toLowerCase();
  if (s === 'transparent' || s === 'inherit' || s === 'initial' || s === 'unset') {
    return true;
  }
  const rgb = parseCssColorRgb(s);
  if (!rgb) return false;
  const [r, g, b] = rgb;
  const max = Math.max(r, g, b);
  const min = Math.min(r, g, b);
  const lum = (0.2126 * r + 0.7152 * g + 0.0722 * b) / 255;
  return lum < 0.25 || (max - min < 18 && lum > 0.88);
}

/**
 * Returns true when pasted clipboard HTML only contains terminal/wrapper styling
 * (`span`, `div`, `p`, `br`, `pre`, `code`, `font`) without rich semantic markup.
 */
export function isPlainTerminalHtml(html: string): boolean {
  if (!html.trim()) return true;
  const doc = new DOMParser().parseFromString(html, 'text/html');
  const richSelector =
    'h1,h2,h3,h4,h5,h6,table,ul,ol,li,a,img,blockquote,strong,b,em,i,u,del,s,mark,hr';
  return doc.body.querySelector(richSelector) === null;
}

/**
 * Cleans pasted clipboard HTML by removing dark/terminal inline backgrounds,
 * unreadable gray/black/white text colors, and pasted editor font overrides.
 */
export function cleanPastedHtml(html: string): string {
  if (!html) return '';
  const sanitized = sanitizeHtml(html);
  const doc = new DOMParser().parseFromString(sanitized, 'text/html');
  const strippedProps = new Set([
    'background',
    'background-color',
    'font-family',
    'font-size',
    'line-height',
    'letter-spacing',
    'white-space',
  ]);

  for (const el of Array.from(doc.body.querySelectorAll('*'))) {
    const cls = el.getAttribute('class');
    if (cls !== null) {
      if (!(el.tagName === 'CODE' && /\blanguage-\S+/i.test(cls))) {
        el.removeAttribute('class');
      }
    }

    const styleAttr = el.getAttribute('style');
    if (!styleAttr) continue;

    const kept: string[] = [];
    for (const decl of styleAttr.split(';')) {
      const colonIdx = decl.indexOf(':');
      if (colonIdx <= 0) continue;
      const prop = decl.slice(0, colonIdx).trim().toLowerCase();
      const val = decl.slice(colonIdx + 1).trim();
      if (!prop || !val) continue;

      if (prop === 'background' || prop === 'background-color') {
        if (el.tagName === 'MARK' && !isTerminalMarkBackground(val)) {
          kept.push(`${prop}: ${val}`);
        }
        continue;
      }

      if (strippedProps.has(prop)) {
        continue;
      }

      if (prop === 'color' && isAchromaticOrExtremeColor(val)) {
        continue;
      }

      kept.push(`${prop}: ${val}`);
    }

    if (kept.length > 0) {
      el.setAttribute('style', kept.join('; '));
    } else {
      el.removeAttribute('style');
    }
  }

  // TipTap's CodeBlock strips all inline Color marks inside <pre>.
  // When pasted terminal output has colored spans inside a non-language <pre>,
  // unwrap it into a <p> with <br> line breaks so ANSI/syntax colors survive.
  for (const pre of Array.from(doc.body.querySelectorAll('pre'))) {
    const hasLangCode = pre.querySelector('code[class*="language-"]') !== null;
    const hasColoredChildren = Array.from(pre.querySelectorAll('[style]')).some((el) =>
      /(?:^|;)\s*color\s*:/i.test(el.getAttribute('style') ?? ''),
    );
    if (hasLangCode || !hasColoredChildren) {
      continue;
    }

    const walker = doc.createTreeWalker(pre, NodeFilter.SHOW_TEXT);
    const textNodes: Text[] = [];
    let curNode = walker.nextNode();
    while (curNode) {
      textNodes.push(curNode as Text);
      curNode = walker.nextNode();
    }
    for (const tn of textNodes) {
      const text = tn.nodeValue ?? '';
      if (!text.includes('\n')) continue;
      const frag = doc.createDocumentFragment();
      const parts = text.split(/\r?\n/);
      parts.forEach((part, idx) => {
        if (part) frag.appendChild(doc.createTextNode(part));
        if (idx < parts.length - 1) frag.appendChild(doc.createElement('br'));
      });
      tn.replaceWith(frag);
    }

    const p = doc.createElement('p');
    while (pre.firstChild) {
      p.appendChild(pre.firstChild);
    }
    pre.replaceWith(p);
  }

  return doc.body.innerHTML;
}

/**
 * Extracts normalized plain text from HTML for local FTS5 indexing and excerpts.
 */
export function htmlToPlainText(html: string): string {
  if (!html) return '';
  const doc = new DOMParser().parseFromString(html, 'text/html');
  const blockTags = new Set([
    'P',
    'DIV',
    'H1',
    'H2',
    'H3',
    'H4',
    'H5',
    'H6',
    'LI',
    'BLOCKQUOTE',
    'PRE',
    'TR',
    'HR',
  ]);
  const parts: string[] = [];

  function walk(node: Node) {
    if (node.nodeType === Node.TEXT_NODE) {
      const text = node.textContent ?? '';
      if (text) parts.push(text);
      return;
    }
    if (node.nodeType !== Node.ELEMENT_NODE) return;
    const el = node as Element;
    if (el.tagName === 'BR') {
      parts.push('\n');
      return;
    }
    if (el.tagName === 'TD' || el.tagName === 'TH') {
      for (const child of el.childNodes) walk(child);
      parts.push(' ');
      return;
    }
    for (const child of el.childNodes) {
      walk(child);
    }
    if (blockTags.has(el.tagName)) {
      parts.push('\n');
    }
  }

  walk(doc.body);
  return parts
    .join('')
    .replace(/[ \t]+\n/g, '\n')
    .replace(/\n{3,}/g, '\n\n')
    .trim();
}

/**
 * Converts canonical HTML to clean GFM Markdown (including TipTap task checklists).
 */
export function htmlToMarkdown(html: string): string {
  if (!html.trim()) return '';
  return turndown.turndown(sanitizeHtml(html)).trim();
}

/**
 * Converts Markdown (including GFM tables and `[ ]`/`[x]` task lists) into sanitized TipTap-compatible HTML.
 */
export function markdownToHtml(markdown: string): string {
  if (!markdown.trim()) return '';
  const rawHtml = mdParser.render(markdown);
  const doc = new DOMParser().parseFromString(rawHtml, 'text/html');

  // Transform standard markdown-it `<ul><li>[ ] text</li></ul>` into TipTap TaskList markup
  const lists = Array.from(doc.querySelectorAll('ul'));
  for (const ul of lists) {
    const directItems = Array.from(ul.children).filter((el) => el.tagName === 'LI');
    if (directItems.length === 0) continue;

    const allTaskItems = directItems.every((li) =>
      /^\s*\[([ xX])\]\s+/.test(li.textContent ?? ''),
    );
    if (!allTaskItems) continue;

    ul.setAttribute('data-type', 'taskList');
    for (const li of directItems) {
      const match = (li.innerHTML ?? '').match(/^\s*(?:<p>)?\[([ xX])\]\s+/);
      const checked = match ? match[1].toLowerCase() === 'x' : false;
      li.setAttribute('data-type', 'taskItem');
      li.setAttribute('data-checked', checked ? 'true' : 'false');

      let inner = li.innerHTML;
      if (inner.trimStart().startsWith('<p>')) {
        inner = inner.replace(/^\s*<p>\s*\[[ xX]\]\s+/, '<p>');
      } else {
        inner = `<p>${inner.replace(/^\s*\[[ xX]\]\s+/, '')}</p>`;
      }

      li.innerHTML = `<label><input type="checkbox"${checked ? ' checked' : ''}></label><div>${inner}</div>`;
    }
  }

  return sanitizeHtml(doc.body.innerHTML);
}

/**
 * Heuristic check to detect whether pasted plain text is Markdown rather than ordinary prose.
 */
export function looksLikeMarkdown(text: string): boolean {
  const trimmed = text.trim();
  if (!trimmed || trimmed.length < 3) return false;

  // Reject single bare URLs
  if (/^https?:\/\/\S+$/i.test(trimmed)) return false;

  const patterns: RegExp[] = [
    /^#{1,6}\s+\S/m, // ATX headings
    /^```[\s\S]*```/m, // Fenced code blocks
    /^>\s+\S/m, // Blockquote
    /^[-*+]\s+\[[ xX]\]\s+\S/m, // Task list items
    /^(?:[-*+]|\d+\.)\s+\S.*\n(?:[-*+]|\d+\.)\s+\S/m, // Multi-line lists
    /\[[^\]]+\]\(https?:\/\/[^)]+\)/, // Markdown link
    /\*\*[^*\n]+\*\*/, // Bold
    /`[^`\n]+`/, // Inline code
    /^\|.+\|\s*\n\|[-:\s|]+\|/m, // GFM table
  ];

  return patterns.some((re) => re.test(trimmed));
}

/**
 * Formats an ISO-8601 timestamp into concise Traditional Chinese relative/calendar time.
 */
export function formatRelativeTimeZh(iso: string): string {
  const date = new Date(iso);
  if (Number.isNaN(date.getTime())) return '';

  const now = new Date();
  const diffMs = now.getTime() - date.getTime();
  const diffMin = Math.floor(diffMs / 60_000);

  if (diffMin < 1) return '剛剛';
  if (diffMin < 60) return `${diffMin} 分鐘前`;

  const startOfToday = new Date(now.getFullYear(), now.getMonth(), now.getDate()).getTime();
  const startOfYesterday = startOfToday - 86_400_000;
  const targetTime = date.getTime();

  const hh = String(date.getHours()).padStart(2, '0');
  const mm = String(date.getMinutes()).padStart(2, '0');

  if (targetTime >= startOfToday) return `今天 ${hh}:${mm}`;
  if (targetTime >= startOfYesterday) return `昨天 ${hh}:${mm}`;

  const y = date.getFullYear();
  const m = String(date.getMonth() + 1).padStart(2, '0');
  const d = String(date.getDate()).padStart(2, '0');
  return y === now.getFullYear() ? `${m}/${d}` : `${y}/${m}/${d}`;
}

export function isWindowsWebview(): boolean {
  if (typeof navigator === 'undefined') return false;
  return /windows/i.test(navigator.userAgent);
}

/**
 * Converts a canonical `mynote-media://localhost/<sha256>` URI for the current WebView runtime.
 */
export function toWebviewMediaUrl(
  url: string,
  windowsRuntime = isWindowsWebview(),
): string {
  if (!windowsRuntime) return url;
  return url.replace(
    /^mynote-media:\/\/localhost\/([a-f0-9]{64})/i,
    'http://mynote-media.localhost/$1',
  );
}

/**
 * Rewrites canonical `mynote-media://localhost/...` URLs inside HTML for rendering in WebView.
 */
export function resolveMediaUrlsForWebview(
  html: string,
  windowsRuntime = isWindowsWebview(),
): string {
  if (!windowsRuntime || !html) return html;
  return html.replace(
    /mynote-media:\/\/localhost\/([a-f0-9]{64})/gi,
    'http://mynote-media.localhost/$1',
  );
}

/**
 * Normalizes platform-specific WebView media URLs back to canonical `mynote-media://localhost/<sha256>` for storage.
 */
export function normalizeMediaUrlsForStorage(html: string): string {
  if (!html) return '';
  return html.replace(
    /https?:\/\/mynote-media\.localhost\/([a-f0-9]{64})/gi,
    'mynote-media://localhost/$1',
  );
}

const MEDIA_SHA256_RE = /(?:mynote-media:\/\/localhost\/|https?:\/\/mynote-media\.localhost\/)([a-f0-9]{64})/i;

/**
 * Extracts the lowercase 64-char SHA-256 hash from an internal media URL, or returns null.
 */
export function extractMediaSha256(url: string): string | null {
  if (!url) return null;
  const match = MEDIA_SHA256_RE.exec(url);
  return match ? match[1].toLowerCase() : null;
}

/**
 * Collects all internal media SHA-256 hashes currently referenced by `<img>` tags in note HTML.
 */
export function extractInlineMediaHashes(html: string): Set<string> {
  const hashes = new Set<string>();
  if (!html) return hashes;
  const normalized = normalizeMediaUrlsForStorage(html);
  const imgSrcRe = /<img\b[^>]*\bsrc=["']([^"']+)["']/gi;
  let match: RegExpExecArray | null;
  while ((match = imgSrcRe.exec(normalized)) !== null) {
    const hash = extractMediaSha256(match[1]);
    if (hash) hashes.add(hash);
  }
  return hashes;
}

/**
 * Removes all inline `<img>` tags pointing to the specified SHA-256 attachment from HTML.
 */
export function removeMediaImagesFromHtml(html: string, sha256: string): string {
  if (!html || !sha256) return normalizeMediaUrlsForStorage(html);
  const target = sha256.toLowerCase();
  const normalized = normalizeMediaUrlsForStorage(html);

  if (typeof DOMParser !== 'undefined') {
    const doc = new DOMParser().parseFromString(normalized, 'text/html');
    let changed = false;
    for (const img of Array.from(doc.querySelectorAll('img'))) {
      const hash = extractMediaSha256(img.getAttribute('src') ?? '');
      if (hash !== target) continue;
      changed = true;
      const parent = img.parentElement;
      img.remove();
      if (
        parent &&
        parent.tagName === 'P' &&
        parent.childNodes.length === 0 &&
        !parent.textContent?.trim()
      ) {
        parent.remove();
      }
    }
    return changed ? doc.body.innerHTML : normalized;
  }

  return normalized.replace(/<img\b[^>]*\bsrc=["']([^"']+)["'][^>]*\/?>/gi, (tag, src: string) =>
    extractMediaSha256(src) === target ? '' : tag,
  );
}

export function formatFileSizeZh(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  return `${(bytes / (1024 * 1024)).toFixed(2)} MB`;
}

/**
 * Normalizes JS Errors, plain strings, and serialized Tauri `{ code, message }` error objects into readable messages.
 */
export function formatErrorMessage(err: unknown): string {
  if (err instanceof Error && err.message) {
    return err.message;
  }
  if (typeof err === 'string') {
    return err;
  }
  if (err && typeof err === 'object') {
    const record = err as Record<string, unknown>;
    if (typeof record.message === 'string' && record.message.trim()) {
      return record.message;
    }
    try {
      return JSON.stringify(err);
    } catch {
      // fall through
    }
  }
  return String(err);
}
