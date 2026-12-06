// @vitest-environment jsdom
import { describe, expect, it } from 'vitest';
import {
  cleanPastedHtml,
  extractInlineMediaHashes,
  extractMediaSha256,
  htmlToMarkdown,
  htmlToPlainText,
  isPlainTerminalHtml,
  looksLikeMarkdown,
  markdownToHtml,
  removeMediaImagesFromHtml,
  sanitizeHtml,
  sanitizeSnippet,
} from './content';

describe('content conversion & sanitization utilities', () => {
  it('sanitizeHtml strips scripts, event handlers, and javascript URIs while keeping safe TipTap markup', () => {
    const dirty = `
      <h1>標題</h1>
      <p onclick="alert(1)">安全文字</p>
      <a href="javascript:alert(2)">惡意連結</a>
      <script>window.hacked = true;</script>
      <ul data-type="taskList">
        <li data-type="taskItem" data-checked="true">
          <label><input type="checkbox" checked></label>
          <div><p>已完成事項</p></div>
        </li>
      </ul>
      <table><tr><th colspan="2">表頭</th></tr></table>
    `;
    const clean = sanitizeHtml(dirty);
    expect(clean).not.toContain('<script');
    expect(clean).not.toContain('onclick');
    expect(clean).not.toContain('javascript:');
    expect(clean).toContain('<h1>標題</h1>');
    expect(clean).toContain('data-type="taskList"');
    expect(clean).toContain('data-checked="true"');
    expect(clean).toContain('colspan="2"');
  });

  it('sanitizeSnippet keeps only <mark> tags', () => {
    const raw = '結果：<mark>雲端同步</mark> <script>alert(1)</script> <b>粗體</b>';
    const clean = sanitizeSnippet(raw);
    expect(clean).toBe('結果：<mark>雲端同步</mark>  粗體');
  });

  it('converts Markdown with headings, code blocks, tables, and task lists to HTML and back', () => {
    const md = [
      '# 專案計畫',
      '',
      '這是 **粗體** 與 *斜體*。',
      '',
      '- [x] 完成資料庫',
      '- [ ] 完成前端介面',
      '',
      '| 項目 | 狀態 |',
      '| --- | --- |',
      '| SQLite | 就緒 |',
      '',
      '```ts',
      'const x = 1;',
      '```',
    ].join('\n');

    const html = markdownToHtml(md);
    expect(html).toContain('<h1>專案計畫</h1>');
    expect(html).toContain('<strong>粗體</strong>');
    expect(html).toContain('data-type="taskList"');
    expect(html).toContain('data-checked="true"');
    expect(html).toContain('data-checked="false"');
    expect(html).toContain('<table>');

    const roundtripMd = htmlToMarkdown(html);
    expect(roundtripMd).toContain('# 專案計畫');
    expect(roundtripMd).toContain('- [x] 完成資料庫');
    expect(roundtripMd).toContain('- [ ] 完成前端介面');
    expect(roundtripMd).toContain('```ts');
    expect(roundtripMd).toContain('| 項目 | 狀態 |');
  });

  it('looksLikeMarkdown detects Markdown syntax without false-positiving plain prose or bare URLs', () => {
    expect(looksLikeMarkdown('# 標題\n內容')).toBe(true);
    expect(looksLikeMarkdown('- [ ] 待辦事項')).toBe(true);
    expect(looksLikeMarkdown('使用 `rusqlite` 與 **Tauri**')).toBe(true);
    expect(looksLikeMarkdown('[myNote](https://example.com)')).toBe(true);

    expect(looksLikeMarkdown('https://example.com/some/path')).toBe(false);
    expect(looksLikeMarkdown('這是一段普通的中文筆記內容，沒有任何語法標記。')).toBe(false);
  });

  it('htmlToPlainText extracts readable block-separated plain text', () => {
    const html = '<h1>標題</h1><p>第一段</p><p>第二段 <strong>重點</strong></p>';
    const plain = htmlToPlainText(html);
    expect(plain).toBe('標題\n第一段\n第二段 重點');
  });

  it('cleanPastedHtml preserves ANSI/syntax colors from Konsole while stripping dark backgrounds and default neutral text colors', () => {
    const konsoleColoredHtml =
      '<pre style="font-family:\'JetBrains Mono\';background-color:#232629;color:#fcfcfc;">' +
      '<span style="color:#11d116;background-color:#232629;">user@host</span> ' +
      '<span style="color:#1d99f3;">~/repo</span>\n' +
      '<span style="color:#ed1515;">error:</span> ' +
      '<span style="color:#ffff55;">warning</span> ' +
      '<span style="color:#fcfcfc;background-color:#000000;">plain text</span>' +
      '</pre>';
    expect(isPlainTerminalHtml(konsoleColoredHtml)).toBe(true);

    const cleanedKonsole = cleanPastedHtml(konsoleColoredHtml);
    expect(cleanedKonsole).not.toContain('#232629');
    expect(cleanedKonsole).not.toContain('#000000');
    expect(cleanedKonsole).not.toContain('#fcfcfc');
    expect(cleanedKonsole).not.toContain('font-family');
    expect(cleanedKonsole).not.toContain('<pre');
    expect(cleanedKonsole).toContain('<p>');
    expect(cleanedKonsole).toContain('<br>');
    expect(cleanedKonsole).toContain('#11d116');
    expect(cleanedKonsole).toContain('#1d99f3');
    expect(cleanedKonsole).toContain('#ed1515');
    expect(cleanedKonsole).toContain('#ffff55');
    expect(cleanedKonsole).toContain('plain text');

    const richDarkHtml =
      '<p style="background-color:#0d1117;color:#000000;"><strong>標題</strong> 與 <a href="https://example.com">連結</a> <span style="color:#e11d48;">重點</span> <mark style="background-color:#fef08a;">螢光</mark></p>';
    expect(isPlainTerminalHtml(richDarkHtml)).toBe(false);

    const cleanedRich = cleanPastedHtml(richDarkHtml);
    expect(cleanedRich).not.toContain('#0d1117');
    expect(cleanedRich).not.toContain('#000000');
    expect(cleanedRich).toContain('<strong>標題</strong>');
    expect(cleanedRich).toContain('<a href="https://example.com">連結</a>');
    expect(cleanedRich).toContain('#e11d48');
    expect(cleanedRich).toContain('#fef08a');
  });

  it('extracts and removes internal media image hashes safely', () => {
    const h1 = 'a'.repeat(64);
    const h2 = 'b'.repeat(64);
    expect(extractMediaSha256(`mynote-media://localhost/${h1}`)).toBe(h1);
    expect(extractMediaSha256(`http://mynote-media.localhost/${h2.toUpperCase()}`)).toBe(h2);
    expect(extractMediaSha256('https://example.com/pic.png')).toBeNull();

    const html = `<p><img src="http://mynote-media.localhost/${h1}" alt="first"></p><p>Keep text <img src="mynote-media://localhost/${h2}" alt="second"></p>`;
    expect([...extractInlineMediaHashes(html)].sort()).toEqual([h1, h2]);

    const afterRemoveH1 = removeMediaImagesFromHtml(html, h1);
    expect(afterRemoveH1).not.toContain(h1);
    expect(afterRemoveH1).toContain(`mynote-media://localhost/${h2}`);
    expect(afterRemoveH1).toContain('Keep text');

    const afterRemoveH2 = removeMediaImagesFromHtml(afterRemoveH1, h2);
    expect(afterRemoveH2).not.toContain(h2);
    expect(afterRemoveH2).toContain('Keep text');
  });
});
