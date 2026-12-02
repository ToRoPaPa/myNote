export interface TextMatchRange {
  from: number;
  to: number;
}

export interface HeadingOutlineItem {
  index: number;
  domIndex: number;
  level: 1 | 2 | 3;
  text: string;
}

/**
 * Find all non-overlapping occurrences of `query` inside `text`.
 */
export function findTextMatches(
  text: string,
  query: string,
  caseSensitive = false,
): TextMatchRange[] {
  if (!query) return [];
  const haystack = caseSensitive ? text : text.toLowerCase();
  const needle = caseSensitive ? query : query.toLowerCase();
  if (!needle) return [];

  const matches: TextMatchRange[] = [];
  let cursor = 0;
  while (cursor <= haystack.length - needle.length) {
    const idx = haystack.indexOf(needle, cursor);
    if (idx === -1) break;
    matches.push({ from: idx, to: idx + needle.length });
    cursor = idx + needle.length;
  }
  return matches;
}

/**
 * Extract non-empty H1–H3 headings from sanitized note HTML while tracking
 * the exact DOM index among all `h1, h2, h3` elements for reliable scrolling.
 */
export function extractHeadingsFromHtml(html: string): HeadingOutlineItem[] {
  if (!html || typeof DOMParser === 'undefined') return [];
  const doc = new DOMParser().parseFromString(html, 'text/html');
  const elements = Array.from(doc.querySelectorAll('h1, h2, h3'));
  const out: HeadingOutlineItem[] = [];

  elements.forEach((el, domIndex) => {
    const text = (el.textContent ?? '').replace(/\s+/g, ' ').trim();
    if (!text) return;
    const tag = el.tagName.toUpperCase();
    const level: 1 | 2 | 3 = tag === 'H1' ? 1 : tag === 'H2' ? 2 : 3;
    out.push({
      index: out.length,
      domIndex,
      level,
      text,
    });
  });

  return out;
}

function stripInlineMarkdownHeading(raw: string): string {
  return raw
    .replace(/!\[([^\]]*)\]\([^)]*\)/g, '$1')
    .replace(/\[([^\]]+)\]\([^)]*\)/g, '$1')
    .replace(/`([^`]*)`/g, '$1')
    .replace(/[*_~]+/g, '')
    .replace(/\s+/g, ' ')
    .trim();
}

/**
 * Find the 1-based line number of a heading in Markdown source, ignoring
 * lines inside fenced code blocks (``` or ~~~).
 */
export function findMarkdownHeadingLine(
  source: string,
  target: HeadingOutlineItem,
): number | null {
  const lines = source.split(/\r?\n/);
  const headings: Array<{ line: number; level: number; text: string }> = [];
  let activeFence: string | null = null;

  for (let i = 0; i < lines.length; i += 1) {
    const trimmed = lines[i].trimStart();
    const fenceMatch = trimmed.match(/^(```+|~~~+)/);
    if (fenceMatch) {
      const marker = fenceMatch[1][0];
      if (!activeFence) {
        activeFence = marker;
      } else if (activeFence === marker) {
        activeFence = null;
      }
      continue;
    }
    if (activeFence) continue;

    const atxMatch = trimmed.match(/^(#{1,3})\s+(.+?)\s*#*$/);
    if (atxMatch) {
      const cleanText = stripInlineMarkdownHeading(atxMatch[2]);
      if (cleanText) {
        headings.push({
          line: i + 1,
          level: atxMatch[1].length,
          text: cleanText,
        });
      }
    }
  }

  const byIndex = headings[target.index];
  if (
    byIndex &&
    byIndex.level === target.level &&
    byIndex.text === target.text
  ) {
    return byIndex.line;
  }

  const fallback = headings.find(
    (h) => h.level === target.level && h.text === target.text,
  );
  return fallback?.line ?? byIndex?.line ?? null;
}

/**
 * Find the 1-based line number of the `target.domIndex`-th `<h1>`–`<h3>` tag in HTML source.
 */
export function findHtmlHeadingLine(
  source: string,
  target: HeadingOutlineItem,
): number | null {
  const regex = /<h([1-3])\b[^>]*>/gi;
  let matchIndex = 0;
  let match: RegExpExecArray | null;
  while ((match = regex.exec(source)) !== null) {
    if (matchIndex === target.domIndex) {
      let line = 1;
      for (let i = 0; i < match.index; i += 1) {
        if (source.charCodeAt(i) === 10) line += 1;
      }
      return line;
    }
    matchIndex += 1;
  }
  return null;
}
