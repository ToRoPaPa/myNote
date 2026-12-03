import { sanitizeHtml } from '@/utils/content';

export interface PdfTextSpan {
  str: string;
  x: number;
  y: number;
  height: number;
  width?: number;
  hasEOL?: boolean;
}

export interface ExtractedPdfResult {
  title: string;
  contentHtml: string;
  pageCount: number;
  hasText: boolean;
}

const SCANNED_PDF_FALLBACK_HTML =
  '<p>（此 PDF 為掃描圖片或無法擷取文字，原始 PDF 檔案已附加於下方附件列，可另存或檢視。）</p>';

function escapeHtml(text: string): string {
  return text
    .replaceAll('&', '&amp;')
    .replaceAll('<', '&lt;')
    .replaceAll('>', '&gt;')
    .replaceAll('"', '&quot;');
}

function isCjkChar(ch: string): boolean {
  return /[\u3040-\u30ff\u3400-\u9fff\uf900-\ufaff\uff00-\uffef]/.test(ch);
}

function shouldInsertSpace(prev: string, next: string): boolean {
  if (!prev || !next) return false;
  if (/\s$/.test(prev) || /^\s/.test(next)) return false;
  const lastChar = prev[prev.length - 1];
  const firstChar = next[0];
  if (isCjkChar(lastChar) && isCjkChar(firstChar)) return false;
  // Insert space between ASCII/Latin words/digits across PDF spans
  return /[A-Za-z0-9]/.test(lastChar) && /[A-Za-z0-9]/.test(firstChar);
}

function estimateSpanWidth(text: string, height: number): number {
  let width = 0;
  for (const ch of text) {
    width += isCjkChar(ch) ? height : height * 0.52;
  }
  return width;
}

/**
 * Reconstructs clean paragraph HTML from positioned PDF text spans across pages.
 */
export function buildHtmlFromPdfPages(pages: PdfTextSpan[][]): {
  contentHtml: string;
  hasText: boolean;
} {
  const parts: string[] = [];
  const multiPage = pages.length > 1;
  let hasText = false;

  for (let pageIdx = 0; pageIdx < pages.length; pageIdx++) {
    const rawSpans = pages[pageIdx].filter((s) => s.str.trim().length > 0 || s.hasEOL);
    if (rawSpans.length === 0) continue;

    // Group spans into horizontal lines ordered from top (larger PDF y) to bottom
    const sorted = [...rawSpans].sort((a, b) => b.y - a.y || a.x - b.x);
    const lines: { y: number; height: number; spans: PdfTextSpan[] }[] = [];

    for (const span of sorted) {
      const h = span.height > 0 ? span.height : 12;
      const lastLine = lines[lines.length - 1];
      const tol = Math.max(3, Math.max(h, lastLine?.height ?? h) * 0.5);
      if (lastLine && Math.abs(lastLine.y - span.y) <= tol) {
        lastLine.spans.push(span);
        lastLine.height = Math.max(lastLine.height, h);
      } else {
        lines.push({ y: span.y, height: h, spans: [span] });
      }
    }

    const lineTexts: { text: string; y: number; height: number }[] = [];
    for (const line of lines) {
      line.spans.sort((a, b) => a.x - b.x);
      let joined = '';
      let prevXEnd: number | null = null;
      for (const span of line.spans) {
        const piece = span.str;
        if (!piece) continue;
        const horizontalGap = prevXEnd !== null ? span.x - prevXEnd : 0;
        const bothCjk =
          joined.length > 0 &&
          isCjkChar(joined[joined.length - 1]) &&
          isCjkChar(piece[0]);
        const gapThreshold = bothCjk
          ? line.height * 1.1
          : Math.max(4, line.height * 0.35);

        if (
          joined &&
          (shouldInsertSpace(joined, piece) ||
            (prevXEnd !== null && horizontalGap > gapThreshold))
        ) {
          if (!/\s$/.test(joined) && !/^\s/.test(piece)) {
            joined += ' ';
          }
        }
        joined += piece;
        const spanWidth =
          span.width && span.width > 0
            ? span.width
            : estimateSpanWidth(piece, line.height);
        prevXEnd = span.x + spanWidth;
      }
      const trimmed = joined.trim();
      if (trimmed) {
        lineTexts.push({ text: trimmed, y: line.y, height: line.height });
      }
    }

    if (lineTexts.length === 0) continue;
    hasText = true;

    if (multiPage) {
      parts.push(`<h3>第 ${pageIdx + 1} 頁</h3>`);
    }

    const paragraphs: string[] = [];
    let currentPara = lineTexts[0].text;
    for (let i = 1; i < lineTexts.length; i++) {
      const prev = lineTexts[i - 1];
      const cur = lineTexts[i];
      const gap = prev.y - cur.y;
      const breakThreshold = Math.max(12, prev.height * 1.65);
      if (gap > breakThreshold) {
        paragraphs.push(currentPara);
        currentPara = cur.text;
      } else {
        currentPara += shouldInsertSpace(currentPara, cur.text)
          ? ` ${cur.text}`
          : cur.text;
      }
    }
    paragraphs.push(currentPara);

    for (const para of paragraphs) {
      parts.push(`<p>${escapeHtml(para)}</p>`);
    }
  }

  if (!hasText) {
    return { contentHtml: SCANNED_PDF_FALLBACK_HTML, hasText: false };
  }

  return { contentHtml: parts.join('\n'), hasText: true };
}

// PDF.js exposes an identity fallback map (firstChar/lastChar) when no
// Unicode mapping is available. With ETen Big5 fonts these values are glyph IDs.
export function hasUnmappedBig5Font(font: { name?: string; toUnicode?: { firstChar?: number } } | null) {
  return /(?:ETen|B5)-[HV]/i.test(font?.name ?? '') && typeof font?.toUnicode?.firstChar === 'number';
}

export async function loadPdf(data: Uint8Array, inspectFonts = false) {
  const pdfAssetRoot = new URL(import.meta.env.BASE_URL + 'pdf-assets/', window.location.href).href;
  const pdfjs = await import('pdfjs-dist/legacy/build/pdf.mjs');
  pdfjs.GlobalWorkerOptions.workerSrc = new URL(
    'pdfjs-dist/legacy/build/pdf.worker.min.mjs',
    import.meta.url,
  ).toString();

  return pdfjs.getDocument({
    data,
    cMapUrl: pdfAssetRoot + 'cmaps/',
    cMapPacked: true,
    standardFontDataUrl: pdfAssetRoot + 'standard_fonts/',
    fontExtraProperties: inspectFonts,
    isEvalSupported: false,
  });
}

/**
 * Extracts text and metadata from a PDF byte buffer via lazy-loaded PDF.js.
 */
export async function extractPdfContent(
  data: Uint8Array,
  fallbackTitle: string,
): Promise<ExtractedPdfResult> {
  const pdf = await (await loadPdf(data, true)).promise;

  try {
    let title = fallbackTitle;
    try {
      const meta = await pdf.getMetadata();
      const infoTitle = (meta?.info as { Title?: unknown } | undefined)?.Title;
      if (typeof infoTitle === 'string' && infoTitle.trim().length > 0) {
        title = infoTitle.trim();
      }
    } catch {
      // Ignore malformed PDF metadata and keep filename fallback
    }

    const pages: PdfTextSpan[][] = [];
    for (let i = 1; i <= pdf.numPages; i++) {
      const page = await pdf.getPage(i);
      const tc = await page.getTextContent();
      await page.getOperatorList();
      const unmapped = tc.items.some((item) => 'fontName' in item && page.commonObjs.has(item.fontName)
        && hasUnmappedBig5Font(page.commonObjs.get(item.fontName)));
      if (unmapped) {
        return { title, contentHtml: '', pageCount: pdf.numPages, hasText: false };
      }
      const spans: PdfTextSpan[] = [];
      for (const item of tc.items) {
        if ('str' in item) {
          const t = Array.isArray(item.transform) ? item.transform : [1, 0, 0, 12, 0, 0];
          spans.push({
            str: item.str,
            x: Number(t[4] ?? 0),
            y: Number(t[5] ?? 0),
            height: Number(item.height ?? Math.abs(Number(t[3] ?? 12))),
            width: Number(item.width ?? 0),
            hasEOL: item.hasEOL,
          });
        }
      }
      pages.push(spans);
      page.cleanup();
    }

    const { contentHtml, hasText } = buildHtmlFromPdfPages(pages);
    return {
      title,
      contentHtml: sanitizeHtml(contentHtml),
      pageCount: pdf.numPages,
      hasText,
    };
  } finally {
    await pdf.destroy();
  }
}


// Render for OCR independently of the display size so small print stays legible.
export async function renderPdfPageForOcr(pdf: import('pdfjs-dist').PDFDocumentProxy, number: number) {
  const page = await pdf.getPage(number);
  const base = page.getViewport({ scale: 1 });
  const scale = Math.min(3, 3200 / Math.max(base.width, base.height));
  const viewport = page.getViewport({ scale });
  const canvas = document.createElement('canvas');
  canvas.width = Math.ceil(viewport.width);
  canvas.height = Math.ceil(viewport.height);
  try {
    const context = canvas.getContext('2d');
    if (!context) throw new Error('無法建立 OCR 頁面影像');
    await page.render({ canvasContext: context, viewport }).promise;
    for (const quality of [0.9, 0.75, 0.55, 0.35]) {
      const image = await new Promise<Blob | null>((done) => canvas.toBlob(done, 'image/jpeg', quality));
      if (image && image.size <= 2_000_000) return new Uint8Array(await image.arrayBuffer());
    }
    throw new Error('本頁影像超過 Google OCR 的 2 MB 建議大小');
  } finally {
    canvas.width = canvas.height = 0;
  }
}
