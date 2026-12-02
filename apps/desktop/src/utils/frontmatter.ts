export interface ParsedMarkdownFrontmatter {
  title?: string;
  createdAt?: string;
  updatedAt?: string;
  notebookName?: string;
  tags: string[];
  isPinned?: boolean;
  sourceUrl?: string;
  body: string;
}

function unquoteYamlValue(raw: string): string {
  const s = raw.trim();
  if (
    (s.startsWith('"') && s.endsWith('"') && s.length >= 2) ||
    (s.startsWith("'") && s.endsWith("'") && s.length >= 2)
  ) {
    return s.slice(1, -1).trim();
  }
  return s;
}

function parseInlineArray(raw: string): string[] {
  const inner = raw.trim().slice(1, -1).trim();
  if (!inner) return [];
  return inner
    .split(',')
    .map((part) => unquoteYamlValue(part))
    .filter(Boolean);
}

/**
 * Parses common ISO, epoch, or UpNote-localized timestamps (e.g.
 * `2021-05-18 10:45:56 Eastern Daylight Time`) into an ISO 8601 string.
 */
export function parseTimestampToIso(raw: string): string | undefined {
  const cleaned = unquoteYamlValue(raw);
  if (!cleaned) return undefined;

  if (/^\d{10,13}$/.test(cleaned)) {
    const num = Number(cleaned);
    const ms = cleaned.length <= 10 ? num * 1000 : num;
    const d = new Date(ms);
    if (!Number.isNaN(d.getTime())) {
      return d.toISOString();
    }
  }

  const direct = Date.parse(cleaned);
  if (!Number.isNaN(direct)) {
    return new Date(direct).toISOString();
  }

  // UpNote exports timestamps like: "2021-05-18 10:45:56 Taipei Standard Time"
  const ymdTimeMatch = cleaned.match(
    /^(\d{4})[-/](\d{2})[-/](\d{2})(?:[T\s](\d{2}):(\d{2})(?::(\d{2}))?)?/,
  );
  if (ymdTimeMatch) {
    const [, y, m, d, hh = '00', mm = '00', ss = '00'] = ymdTimeMatch;
    const parsed = new Date(
      Number(y),
      Number(m) - 1,
      Number(d),
      Number(hh),
      Number(mm),
      Number(ss),
    );
    if (!Number.isNaN(parsed.getTime())) {
      return parsed.toISOString();
    }
  }

  return undefined;
}

/**
 * Extracts YAML frontmatter metadata from Markdown notes (including UpNote Markdown exports).
 */
export function parseMarkdownFrontmatter(raw: string): ParsedMarkdownFrontmatter {
  const text = raw.replace(/^\uFEFF/, '');
  const match = text.match(/^---[ \t]*\r?\n([\s\S]*?)\r?\n(?:---|\.\.\.)[ \t]*(?:\r?\n|$)/);
  if (!match) {
    return { tags: [], body: raw };
  }

  const yamlBlock = match[1];
  const body = text.slice(match[0].length);
  const lines = yamlBlock.split(/\r?\n/);

  const map = new Map<string, string | string[]>();
  let currentListKey: string | null = null;

  for (const line of lines) {
    if (!line.trim() || line.trim().startsWith('#')) {
      continue;
    }

    const listItemMatch = line.match(/^[ \t]+-\s*(.+)$/);
    if (listItemMatch && currentListKey) {
      const existing = map.get(currentListKey);
      const val = unquoteYamlValue(listItemMatch[1]);
      if (Array.isArray(existing) && val) {
        existing.push(val);
      }
      continue;
    }

    const kvMatch = line.match(/^([A-Za-z0-9_-]+)[ \t]*:[ \t]*(.*)$/);
    if (!kvMatch) {
      currentListKey = null;
      continue;
    }

    const key = kvMatch[1].toLowerCase();
    const rawVal = kvMatch[2].trim();

    if (rawVal === '' || rawVal === '|' || rawVal === '>') {
      map.set(key, []);
      currentListKey = key;
    } else if (rawVal.startsWith('[') && rawVal.endsWith(']')) {
      map.set(key, parseInlineArray(rawVal));
      currentListKey = null;
    } else {
      map.set(key, unquoteYamlValue(rawVal));
      currentListKey = null;
    }
  }

  const readScalar = (...keys: string[]): string | undefined => {
    for (const k of keys) {
      const v = map.get(k);
      if (typeof v === 'string' && v.trim()) return v.trim();
      if (Array.isArray(v) && v.length > 0 && v[0].trim()) return v[0].trim();
    }
    return undefined;
  };

  const readList = (...keys: string[]): string[] => {
    const out: string[] = [];
    for (const k of keys) {
      const v = map.get(k);
      if (Array.isArray(v)) {
        out.push(...v);
      } else if (typeof v === 'string' && v.trim()) {
        out.push(...v.split(',').map((s) => s.trim()).filter(Boolean));
      }
    }
    return out;
  };

  const title = readScalar('title');
  const createdRaw = readScalar('created', 'created_at', 'createdat', 'date');
  const updatedRaw = readScalar('updated', 'updated_at', 'updatedat', 'modified', 'lastmod');
  const notebookName = readScalar('notebook', 'notebooks', 'folder', 'category');
  const sourceUrl = readScalar('source', 'source_url', 'sourceurl', 'url');

  const pinnedRaw = readScalar('pinned', 'is_pinned', 'ispinned')?.toLowerCase();
  const isPinned =
    pinnedRaw === 'true' || pinnedRaw === 'yes' || pinnedRaw === '1'
      ? true
      : pinnedRaw === 'false' || pinnedRaw === 'no' || pinnedRaw === '0'
        ? false
        : undefined;

  const seenTags = new Set<string>();
  const tags: string[] = [];
  for (const rawTag of readList('tag', 'tags')) {
    const cleaned = rawTag.trim().replace(/^#/, '').trim();
    if (cleaned && !seenTags.has(cleaned.toLowerCase())) {
      seenTags.add(cleaned.toLowerCase());
      tags.push(cleaned);
    }
  }

  return {
    title,
    createdAt: createdRaw ? parseTimestampToIso(createdRaw) : undefined,
    updatedAt: updatedRaw ? parseTimestampToIso(updatedRaw) : undefined,
    notebookName,
    tags,
    isPinned,
    sourceUrl,
    body,
  };
}
