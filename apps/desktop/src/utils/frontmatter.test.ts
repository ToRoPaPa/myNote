import { describe, expect, it } from 'vitest';
import { parseMarkdownFrontmatter, parseTimestampToIso } from './frontmatter';

describe('parseMarkdownFrontmatter & parseTimestampToIso', () => {
  it('parses UpNote YAML frontmatter dates, tags, notebook, and title cleanly', () => {
    const md = `---
created: 2021-05-18 10:45:56 Eastern Daylight Time
tag:
  - 工作
  - '#重要'
notebook: 專案資料/第一季
title: 季度規劃會議
updated: 2025-11-24 18:30:05 Taipei Standard Time
pinned: true
---

# 季度規劃會議

這是一段 **Markdown** 內容。
`;
    const parsed = parseMarkdownFrontmatter(md);
    expect(parsed.title).toBe('季度規劃會議');
    expect(parsed.notebookName).toBe('專案資料/第一季');
    expect(parsed.tags).toEqual(['工作', '重要']);
    expect(parsed.isPinned).toBe(true);
    expect(parsed.createdAt).toBeDefined();
    expect(parsed.createdAt!.startsWith('2021-05-18T')).toBe(true);
    expect(parsed.updatedAt).toBeDefined();
    expect(parsed.updatedAt!.startsWith('2025-11-24T')).toBe(true);
    expect(parsed.body.trim()).toContain('# 季度規劃會議');
    expect(parsed.body).not.toContain('Eastern Daylight Time');
  });

  it('supports inline arrays and ISO timestamps', () => {
    const md = `---
title: "Quick Note"
tags: [#dev, rust, dev]
created_at: 2026-01-02T03:04:05Z
url: https://example.com/article
---
Body line`;
    const parsed = parseMarkdownFrontmatter(md);
    expect(parsed.title).toBe('Quick Note');
    expect(parsed.tags).toEqual(['dev', 'rust']);
    expect(parsed.createdAt).toBe('2026-01-02T03:04:05.000Z');
    expect(parsed.sourceUrl).toBe('https://example.com/article');
    expect(parsed.body).toBe('Body line');
  });

  it('leaves Markdown without frontmatter untouched', () => {
    const md = `# 純標題\n\n沒有 YAML 區塊的筆記`;
    const parsed = parseMarkdownFrontmatter(md);
    expect(parsed.title).toBeUndefined();
    expect(parsed.tags).toEqual([]);
    expect(parsed.body).toBe(md);
  });

  it('parses epoch timestamps cleanly', () => {
    expect(parseTimestampToIso('1732500420000')).toBe(
      new Date(1732500420000).toISOString(),
    );
  });
});
