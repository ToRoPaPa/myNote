// @vitest-environment jsdom
import { describe, expect, it } from 'vitest';
import type { Note, Notebook } from '@mynote/shared';
import {
  buildAiExportFilename,
  buildNotebookPathMap,
  cleanMarkdownForAi,
  collectDescendantNotebookIds,
  computeAiBundleStats,
  estimateTokensForText,
  formatNotesForAi,
  shiftMarkdownHeadings,
} from './aiExport';

function makeNotebook(partial: Partial<Notebook> & { id: string; name: string }): Notebook {
  return {
    parentId: null,
    icon: null,
    color: null,
    sortOrder: 0,
    createdAt: '2026-12-01T00:00:00Z',
    updatedAt: '2026-12-01T00:00:00Z',
    deletedAt: null,
    version: 1,
    dirty: false,
    ...partial,
  };
}

function makeNote(partial: Partial<Note> & { id: string }): Note {
  return {
    notebookId: null,
    title: '測試筆記',
    contentHtml: '',
    contentPlain: '',
    excerpt: '',
    editorMode: 'wysiwyg',
    sourceUrl: null,
    isPinned: false,
    isTrashed: false,
    trashedAt: null,
    createdAt: '2026-12-01T10:00:00Z',
    updatedAt: '2026-12-05T12:00:00Z',
    deletedAt: null,
    version: 1,
    dirty: false,
    tags: [],
    ...partial,
  };
}

describe('cleanMarkdownForAi', () => {
  it('replaces internal media URLs while keeping external links intact', () => {
    const raw = [
      '![架構圖](mynote-media://abc123.png)',
      '![](http://mynote-media.localhost/img.jpg)',
      '[PDF 原檔](mynote-media://doc.pdf)',
      '[參考網頁](https://example.com/guide)',
      '![外連圖片](https://example.com/pic.png)',
      '',
      '',
      '',
      '結尾文字',
    ].join('\n');

    expect(cleanMarkdownForAi(raw)).toBe(
      [
        '[圖片附件：架構圖]',
        '[圖片附件]',
        '[本機附件：PDF 原檔]',
        '[參考網頁](https://example.com/guide)',
        '![外連圖片](https://example.com/pic.png)',
        '',
        '結尾文字',
      ].join('\n'),
    );
  });
});

describe('shiftMarkdownHeadings', () => {
  it('shifts headings outside fenced code blocks and clamps at H6', () => {
    const md = [
      '# 一級標題',
      '##### 五級標題',
      '```python',
      '# 程式註解不應位移',
      '```',
      '~~~bash',
      '## 也不應位移',
      '~~~',
      '## 二級標題',
    ].join('\n');

    expect(shiftMarkdownHeadings(md, 2)).toBe(
      [
        '### 一級標題',
        '###### 五級標題',
        '```python',
        '# 程式註解不應位移',
        '```',
        '~~~bash',
        '## 也不應位移',
        '~~~',
        '#### 二級標題',
      ].join('\n'),
    );
  });
});

describe('notebook hierarchy helpers', () => {
  it('collects descendant notebook IDs and builds hierarchy paths with cycle safety', () => {
    const notebooks: Notebook[] = [
      makeNotebook({ id: 'root', name: '工作' }),
      makeNotebook({ id: 'sub1', name: '前端', parentId: 'root' }),
      makeNotebook({ id: 'sub2', name: 'Vue', parentId: 'sub1' }),
      makeNotebook({ id: 'cyc1', name: '循環A', parentId: 'cyc2' }),
      makeNotebook({ id: 'cyc2', name: '循環B', parentId: 'cyc1' }),
    ];

    expect(collectDescendantNotebookIds(notebooks, 'root')).toEqual(['root', 'sub1', 'sub2']);
    expect(collectDescendantNotebookIds(notebooks, 'cyc1')).toEqual(['cyc1', 'cyc2']);

    const paths = buildNotebookPathMap(notebooks);
    expect(paths.get('root')).toBe('工作');
    expect(paths.get('sub1')).toBe('工作 / 前端');
    expect(paths.get('sub2')).toBe('工作 / 前端 / Vue');
    expect(paths.get('cyc1')).toBe('循環B / 循環A');
  });
});

describe('formatNotesForAi', () => {
  it('formats a single note with metadata and preset prompt', () => {
    const notebooks = [makeNotebook({ id: 'nb1', name: '研究筆記' })];
    const note = makeNote({
      id: 'n1',
      notebookId: 'nb1',
      title: 'MCP 筆記',
      contentHtml: '<h2>背景</h2><p>重點整理<img src="mynote-media://a.png" alt="圖一" /></p>',
      sourceUrl: 'https://example.com/mcp',
      tags: [
        {
          id: 't1',
          name: 'AI',
          color: null,
          createdAt: '',
          updatedAt: '',
          deletedAt: null,
          version: 1,
          dirty: false,
        },
      ],
    });

    const output = formatNotesForAi([note], {
      includeMetadata: true,
      includeToc: true,
      promptPreset: 'summarize',
      scopeLabel: 'MCP 筆記',
      notebookPathMap: buildNotebookPathMap(notebooks),
    });

    expect(output).toContain('請幫我閱讀以下筆記內容，並用繁體中文整理重點摘要與關鍵結論：');
    expect(output).toContain('# MCP 筆記');
    expect(output).toContain('- 筆記本：研究筆記');
    expect(output).toContain('- 標籤：#AI');
    expect(output).toContain('- 更新時間：2026-12-05');
    expect(output).toContain('- 來源：https://example.com/mcp');
    expect(output).toContain('## 背景');
    expect(output).toContain('[圖片附件：圖一]');
  });

  it('formats multiple notes as a knowledge bundle with TOC and shifted headings', () => {
    const n1 = makeNote({
      id: 'n1',
      title: '第一篇',
      contentHtml: '<h1>段落標題</h1><p>第一篇內文</p>',
      updatedAt: '2026-12-05T00:00:00Z',
    });
    const n2 = makeNote({
      id: 'n2',
      title: '',
      contentHtml: '',
      contentPlain: '',
      updatedAt: '2026-12-04T00:00:00Z',
    });

    const output = formatNotesForAi([n1, n2], {
      includeMetadata: true,
      includeToc: true,
      promptPreset: 'none',
      scopeLabel: '技術文件',
      exportedDate: '2026-12-06',
    });

    expect(output).toContain('# myNote 知識包：技術文件');
    expect(output).toContain('- 筆記數量：2 篇');
    expect(output).toContain('- 匯出時間：2026-12-06');
    expect(output).toContain('## 目錄\n\n1. 第一篇（2026-12-05）\n2. 未命名筆記（2026-12-04）');
    expect(output).toContain('## 1. 第一篇');
    expect(output).toContain('### 段落標題');
    expect(output).toContain('## 2. 未命名筆記');
    expect(output).toContain('(無內文)');
  });
});

describe('token estimation and filenames', () => {
  it('estimates tokens for mixed text and computes size levels', () => {
    expect(estimateTokensForText('')).toBe(0);
    expect(estimateTokensForText('筆記note')).toBe(Math.ceil(2 * 1.2 + 4 / 4));
    expect(computeAiBundleStats('a'.repeat(100), 1).sizeLevel).toBe('ideal');
    expect(computeAiBundleStats('a'.repeat(16000), 2).sizeLevel).toBe('long');
    expect(computeAiBundleStats('a'.repeat(65000), 10).sizeLevel).toBe('very-long');
  });

  it('builds sanitized default filenames per scope', () => {
    expect(buildAiExportFilename({ kind: 'note', noteId: '1', title: 'A/B:C' })).toBe('A_B_C-AI.md');
    expect(buildAiExportFilename({ kind: 'notebook', notebookId: '1', name: '產品' }, true)).toBe(
      'myNote-產品-AI知識包.md',
    );
    expect(buildAiExportFilename({ kind: 'notebook', notebookId: '1', name: '產品' }, false)).toBe(
      'myNote-產品-單層-AI知識包.md',
    );
    expect(buildAiExportFilename({ kind: 'tag', tagId: '1', name: '投資' })).toBe(
      'myNote-標籤_投資-AI知識包.md',
    );
    expect(buildAiExportFilename({ kind: 'selection', noteIds: ['1'], label: '已選 1 篇筆記' })).toBe(
      'myNote-已選 1 篇筆記-AI知識包.md',
    );
  });
});
