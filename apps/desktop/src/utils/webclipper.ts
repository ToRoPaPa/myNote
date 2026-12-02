import { Readability } from '@mozilla/readability';
import { sanitizeHtml } from './content';

export type ClipMode = 'readability' | 'full';

export interface ClippedPageResult {
  title: string;
  contentHtml: string;
  imageUrls: string[];
}

function resolveHttpUrl(raw: string, baseUrl: string): string | null {
  const trimmed = raw.trim();
  if (!trimmed || trimmed.startsWith('data:') || trimmed.startsWith('blob:')) {
    return null;
  }
  try {
    const resolved = new URL(trimmed, baseUrl);
    if (resolved.protocol === 'http:' || resolved.protocol === 'https:') {
      return resolved.href;
    }
    return null;
  } catch {
    return null;
  }
}

function normalizeElementUrls(root: ParentNode, baseUrl: string) {
  for (const img of Array.from(root.querySelectorAll('img'))) {
    const lazySrc =
      img.getAttribute('data-src') ||
      img.getAttribute('data-original') ||
      img.getAttribute('data-lazy-src');
    const rawSrc = lazySrc || img.getAttribute('src') || '';
    const resolved = resolveHttpUrl(rawSrc, baseUrl);
    if (resolved) {
      img.setAttribute('src', resolved);
    } else if (!rawSrc.startsWith('mynote-media://')) {
      img.removeAttribute('src');
    }
    img.removeAttribute('srcset');
    img.removeAttribute('loading');
  }

  for (const link of Array.from(root.querySelectorAll('a[href]'))) {
    const rawHref = link.getAttribute('href') ?? '';
    const resolved = resolveHttpUrl(rawHref, baseUrl);
    if (resolved) {
      link.setAttribute('href', resolved);
    }
  }
}

/**
 * Extracts article or full page HTML from raw fetched webpage HTML, resolving relative URLs and sanitizing output.
 */
export function extractClippedPage(
  rawHtml: string,
  baseUrl: string,
  mode: ClipMode,
): ClippedPageResult {
  const doc = new DOMParser().parseFromString(rawHtml, 'text/html');

  // Remove non-content noise before extraction
  for (const el of Array.from(
    doc.querySelectorAll('script, style, noscript, iframe, svg script'),
  )) {
    el.remove();
  }

  normalizeElementUrls(doc, baseUrl);

  const fallbackTitle =
    doc.querySelector('meta[property="og:title"]')?.getAttribute('content')?.trim() ||
    doc.querySelector('title')?.textContent?.trim() ||
    baseUrl;

  let title = fallbackTitle;
  let extractedHtml = '';

  if (mode === 'readability') {
    const cloned = doc.cloneNode(true) as Document;
    const article = new Readability(cloned).parse();
    if (article?.content) {
      title = article.title?.trim() || fallbackTitle;
      extractedHtml = article.content;
    } else {
      extractedHtml = doc.body?.innerHTML ?? '';
    }
  } else {
    extractedHtml = doc.body?.innerHTML ?? '';
  }

  const cleanHtml = sanitizeHtml(extractedHtml);
  const outDoc = new DOMParser().parseFromString(cleanHtml, 'text/html');
  const seen = new Set<string>();
  const imageUrls: string[] = [];

  for (const img of Array.from(outDoc.querySelectorAll('img[src]'))) {
    const src = img.getAttribute('src') ?? '';
    if (/^https?:\/\//i.test(src) && !seen.has(src)) {
      seen.add(src);
      imageUrls.push(src);
      if (imageUrls.length >= 60) break;
    }
  }

  return {
    title,
    contentHtml: cleanHtml,
    imageUrls,
  };
}

/**
 * Rewrites image `src` attributes in HTML using an `originalUrl -> canonicalMediaUrl` map.
 */
export function rewriteImageUrls(
  html: string,
  urlMap: Record<string, string>,
): string {
  if (!html || Object.keys(urlMap).length === 0) return html;
  const doc = new DOMParser().parseFromString(html, 'text/html');
  for (const img of Array.from(doc.querySelectorAll('img[src]'))) {
    const src = img.getAttribute('src');
    if (src && urlMap[src]) {
      img.setAttribute('src', urlMap[src]);
    }
  }
  return sanitizeHtml(doc.body.innerHTML);
}
