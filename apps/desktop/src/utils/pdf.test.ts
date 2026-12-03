import { describe, expect, it } from 'vitest';
import { buildHtmlFromPdfPages, hasUnmappedBig5Font } from './pdf';

describe('buildHtmlFromPdfPages', () => {
  it('merges CJK lines cleanly and splits paragraphs on large vertical gaps', () => {
    const res = buildHtmlFromPdfPages([
      [
        { str: '第一段第一', x: 40, y: 700, height: 12 },
        { str: '句內容。', x: 100, y: 700, height: 12 },
        { str: '接著第二行。', x: 40, y: 685, height: 12 },
        { str: '這是第二段', x: 40, y: 650, height: 12 },
        { str: '內容。', x: 100, y: 650, height: 12 },
      ],
    ]);

    expect(res.hasText).toBe(true);
    expect(res.contentHtml).toBe(
      '<p>第一段第一句內容。接著第二行。</p>\n<p>這是第二段內容。</p>',
    );
  });

  it('adds page headings for multi-page PDFs and escapes HTML characters', () => {
    const res = buildHtmlFromPdfPages([
      [{ str: 'Page <1> & Hello', x: 20, y: 700, height: 12 }],
      [{ str: 'Second', x: 20, y: 700, height: 12 }, { str: 'page', x: 65, y: 700, height: 12 }],
    ]);

    expect(res.hasText).toBe(true);
    expect(res.contentHtml).toContain('<h3>第 1 頁</h3>');
    expect(res.contentHtml).toContain('<p>Page &lt;1&gt; &amp; Hello</p>');
    expect(res.contentHtml).toContain('<h3>第 2 頁</h3>');
    expect(res.contentHtml).toContain('<p>Second page</p>');
  });

  it('returns fallback note message for scanned PDFs with no selectable text', () => {
    const res = buildHtmlFromPdfPages([[], [{ str: '   ', x: 0, y: 0, height: 12 }]]);

    expect(res.hasText).toBe(false);
    expect(res.contentHtml).toContain('掃描圖片或無法擷取文字');
  });
});

it('recognizes missing Unicode mappings in embedded Big5 fonts', () => {
  const font = { name: 'ZOVHGB+DFKaiShu-SB-EstdP-BF-ETen-B5-H' };
  expect(hasUnmappedBig5Font({ ...font, toUnicode: { firstChar: 0 } })).toBe(true);
  expect(hasUnmappedBig5Font({ ...font, toUnicode: {} })).toBe(false);
  expect(hasUnmappedBig5Font({ name: 'TimesNewRomanPSMT' })).toBe(false);
});
