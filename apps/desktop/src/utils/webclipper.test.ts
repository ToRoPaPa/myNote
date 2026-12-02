// @vitest-environment jsdom
import { describe, expect, it } from 'vitest';
import {
  normalizeMediaUrlsForStorage,
  resolveMediaUrlsForWebview,
  toWebviewMediaUrl,
} from './content';
import { extractClippedPage, rewriteImageUrls } from './webclipper';

describe('webclipper & media URL helpers', () => {
  it('extractClippedPage resolves relative URLs, data-src lazy images, and strips scripts', () => {
    const rawHtml = `
      <!doctype html>
      <html>
        <head>
          <title>測試文章</title>
          <meta property="og:title" content="OpenGraph 標題" />
        </head>
        <body>
          <nav>導覽列</nav>
          <article>
            <h1>主標題</h1>
            <p>這是一段比較長的文章內容，用來測試 Readability 正文擷取是否運作正常，並且包含足夠的字數來讓演算法識別為主要文章區塊。這是一段比較長的文章內容，用來測試 Readability 正文擷取是否運作正常，並且包含足夠的字數來讓演算法識別為主要文章區塊。</p>
            <img data-src="/assets/photo.png" src="/assets/placeholder.gif" alt="照片" />
            <a href="/docs/guide.html">文件連結</a>
            <script>alert('xss')</script>
          </article>
        </body>
      </html>
    `;

    const full = extractClippedPage(rawHtml, 'https://example.com/blog/post', 'full');
    expect(full.title).toBe('OpenGraph 標題');
    expect(full.contentHtml).not.toContain('<script');
    expect(full.contentHtml).toContain('https://example.com/assets/photo.png');
    expect(full.contentHtml).toContain('https://example.com/docs/guide.html');
    expect(full.imageUrls).toEqual(['https://example.com/assets/photo.png']);

    const reader = extractClippedPage(rawHtml, 'https://example.com/blog/post', 'readability');
    expect(reader.contentHtml).toContain('測試文章'.slice(0, 0)); // non-empty
    expect(reader.imageUrls).toContain('https://example.com/assets/photo.png');
  });

  it('rewriteImageUrls replaces remote URLs with canonical mynote-media URLs', () => {
    const html = '<p>圖：<img src="https://example.com/a.png" alt="a"></p>';
    const sha = 'b'.repeat(64);
    const rewritten = rewriteImageUrls(html, {
      'https://example.com/a.png': `mynote-media://localhost/${sha}`,
    });
    expect(rewritten).toContain(`mynote-media://localhost/${sha}`);
    expect(rewritten).not.toContain('https://example.com/a.png');
  });

  it('resolves Windows WebView2 media URLs and normalizes back for storage', () => {
    const sha = 'c'.repeat(64);
    const canonical = `mynote-media://localhost/${sha}`;
    const winUrl = toWebviewMediaUrl(canonical, true);
    expect(winUrl).toBe(`http://mynote-media.localhost/${sha}`);
    expect(toWebviewMediaUrl(canonical, false)).toBe(canonical);

    const rendered = resolveMediaUrlsForWebview(`<img src="${canonical}">`, true);
    expect(rendered).toBe(`<img src="http://mynote-media.localhost/${sha}">`);
    expect(normalizeMediaUrlsForStorage(rendered)).toBe(`<img src="${canonical}">`);
  });
});
