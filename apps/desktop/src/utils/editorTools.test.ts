// @vitest-environment jsdom
import { describe, expect, it } from 'vitest';
import {
  extractHeadingsFromHtml,
  findHtmlHeadingLine,
  findMarkdownHeadingLine,
  findTextMatches,
} from './editorTools';

describe('findTextMatches', () => {
  it('returns empty array for empty query', () => {
    expect(findTextMatches('Hello world', '')).toEqual([]);
  });

  it('finds case-insensitive and case-sensitive matches cleanly', () => {
    expect(findTextMatches('Alpha beta alpha ALPHA', 'alpha', false)).toEqual([
      { from: 0, to: 5 },
      { from: 11, to: 16 },
      { from: 17, to: 22 },
    ]);
    expect(findTextMatches('Alpha beta alpha ALPHA', 'alpha', true)).toEqual([
      { from: 11, to: 16 },
    ]);
  });

  it('handles CJK text and non-overlapping matches', () => {
    expect(findTextMatches('筆記系統與本地筆記備份', '筆記')).toEqual([
      { from: 0, to: 2 },
      { from: 7, to: 9 },
    ]);
    expect(findTextMatches('aaa', 'aa')).toEqual([{ from: 0, to: 2 }]);
  });
});

describe('extractHeadingsFromHtml', () => {
  it('extracts H1-H3 headings, skips empty ones, and preserves domIndex', () => {
    const html = `
      <h1>總覽</h1>
      <h2>   </h2>
      <p>本文內容</p>
      <h2 class="sub">架構與 <strong>安全</strong></h2>
      <h4>忽略的小標</h4>
      <h3>端對端加密</h3>
    `;
    expect(extractHeadingsFromHtml(html)).toEqual([
      { index: 0, domIndex: 0, level: 1, text: '總覽' },
      { index: 1, domIndex: 2, level: 2, text: '架構與 安全' },
      { index: 2, domIndex: 3, level: 3, text: '端對端加密' },
    ]);
  });

  it('returns empty array for empty html', () => {
    expect(extractHeadingsFromHtml('')).toEqual([]);
  });
});

describe('findMarkdownHeadingLine', () => {
  it('ignores headings inside fenced code blocks and preserves duplicate order', () => {
    const md = [
      '# 標題一',
      '',
      '```bash',
      '# 這是程式碼註解不是標題',
      '## 也不是標題',
      '```',
      '',
      '## 細節',
      '### 細節',
      '## 細節',
    ].join('\n');

    expect(
      findMarkdownHeadingLine(md, { index: 0, domIndex: 0, level: 1, text: '標題一' }),
    ).toBe(1);
    expect(
      findMarkdownHeadingLine(md, { index: 1, domIndex: 1, level: 2, text: '細節' }),
    ).toBe(8);
    expect(
      findMarkdownHeadingLine(md, { index: 3, domIndex: 3, level: 2, text: '細節' }),
    ).toBe(10);
  });
});

describe('findHtmlHeadingLine', () => {
  it('locates multiline HTML headings with attributes by domIndex', () => {
    const html = [
      '<div>',
      '  <h1>第一段</h1>',
      '  <p>內容</p>',
      '  <h2 class="section">',
      '    第二段',
      '  </h2>',
      '</div>',
    ].join('\n');

    expect(
      findHtmlHeadingLine(html, { index: 0, domIndex: 0, level: 1, text: '第一段' }),
    ).toBe(2);
    expect(
      findHtmlHeadingLine(html, { index: 1, domIndex: 1, level: 2, text: '第二段' }),
    ).toBe(4);
  });
});
