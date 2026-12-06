import { save } from '@tauri-apps/plugin-dialog';
import { writeTextFile } from '@tauri-apps/plugin-fs';
import type { Note, Notebook } from '@mynote/shared';
import { htmlToMarkdown } from '@/utils/content';

export type AiShareScope =
  | { kind: 'note'; noteId: string; title: string }
  | { kind: 'notebook'; notebookId: string; name: string }
  | { kind: 'tag'; tagId: string; name: string }
  | { kind: 'selection'; noteIds: string[]; label: string };

export type AiPromptPresetId = 'none' | 'summarize' | 'qa' | 'actions';

export interface AiPromptPreset {
  id: AiPromptPresetId;
  label: string;
  prompt: string;
}

export interface AiDestination {
  id: 'chatgpt' | 'gemini' | 'claude';
  name: string;
  url: string;
}

export interface AiExportOptions {
  includeMetadata: boolean;
  includeToc: boolean;
  promptPreset: AiPromptPresetId;
  scopeLabel: string;
  exportedDate?: string;
  notebookPathMap?: Map<string, string>;
}

export interface AiBundleStats {
  noteCount: number;
  charCount: number;
  estimatedTokens: number;
  sizeLevel: 'ideal' | 'long' | 'very-long';
}

export const AI_PROMPT_PRESETS: readonly AiPromptPreset[] = [
  { id: 'none', label: '不加提示（純內容）', prompt: '' },
  {
    id: 'summarize',
    label: '重點摘要',
    prompt: '請幫我閱讀以下筆記內容，並用繁體中文整理重點摘要與關鍵結論：',
  },
  {
    id: 'qa',
    label: '問答參考',
    prompt:
      '以下是我從筆記軟體整理的參考資料。請先閱讀並理解內容，接著等我提問並優先依據這些筆記回答：',
  },
  {
    id: 'actions',
    label: '整理待辦',
    prompt: '請幫我閱讀以下筆記內容，擷取出所有待辦事項、後續行動項目與重要時程：',
  },
];

export const AI_DESTINATIONS: readonly AiDestination[] = [
  { id: 'chatgpt', name: 'ChatGPT', url: 'https://chatgpt.com/' },
  { id: 'gemini', name: 'Gemini', url: 'https://gemini.google.com/app' },
  { id: 'claude', name: 'Claude', url: 'https://claude.ai/new' },
];

const INTERNAL_IMAGE_RE = /!\[([^\]]*)\]\((?:mynote-media:\/\/|https?:\/\/mynote-media\.localhost\/)[^)]*\)/gi;
const INTERNAL_LINK_RE = /\[([^\]]*)\]\((?:mynote-media:\/\/|https?:\/\/mynote-media\.localhost\/)[^)]*\)/gi;
const CJK_CHAR_RE = /[\u3400-\u9FFF\uF900-\uFAFF\u3040-\u30FF\uAC00-\uD7AF]/g;

/**
 * Collects rootId and all descendant notebook IDs with cycle protection.
 */
export function collectDescendantNotebookIds(
  notebooks: readonly Notebook[],
  rootId: string,
): string[] {
  const childrenByParent = new Map<string, string[]>();
  for (const nb of notebooks) {
    if (!nb.parentId) continue;
    const list = childrenByParent.get(nb.parentId) ?? [];
    list.push(nb.id);
    childrenByParent.set(nb.parentId, list);
  }

  const visited = new Set<string>();
  const queue: string[] = [rootId];
  const result: string[] = [];

  while (queue.length > 0) {
    const current = queue.shift()!;
    if (visited.has(current)) continue;
    visited.add(current);
    result.push(current);
    const children = childrenByParent.get(current);
    if (children) {
      for (const childId of children) {
        if (!visited.has(childId)) {
          queue.push(childId);
        }
      }
    }
  }

  return result;
}

/**
 * Builds a map from notebook ID to its full slash-separated hierarchy path.
 */
export function buildNotebookPathMap(notebooks: readonly Notebook[]): Map<string, string> {
  const byId = new Map<string, Notebook>();
  for (const nb of notebooks) {
    byId.set(nb.id, nb);
  }

  const pathMap = new Map<string, string>();
  for (const nb of notebooks) {
    const parts: string[] = [];
    const seen = new Set<string>();
    let cursor: Notebook | undefined = nb;
    while (cursor && !seen.has(cursor.id)) {
      seen.add(cursor.id);
      parts.unshift(cursor.name);
      cursor = cursor.parentId ? byId.get(cursor.parentId) : undefined;
    }
    pathMap.set(nb.id, parts.join(' / '));
  }

  return pathMap;
}

/**
 * Replaces mynote-media internal URLs with readable attachment placeholders and normalizes whitespace.
 */
export function cleanMarkdownForAi(markdown: string): string {
  return markdown
    .replace(/\r\n?/g, '\n')
    .replace(INTERNAL_IMAGE_RE, (_match, alt: string) => {
      const label = alt.trim();
      return label ? `[圖片附件：${label}]` : '[圖片附件]';
    })
    .replace(INTERNAL_LINK_RE, (_match, label: string) => {
      const trimmed = label.trim();
      return trimmed ? `[本機附件：${trimmed}]` : '[本機附件]';
    })
    .replace(/\n{3,}/g, '\n\n')
    .trim();
}

/**
 * Shifts ATX Markdown heading levels outside fenced code blocks, clamped to H6.
 */
export function shiftMarkdownHeadings(markdown: string, delta: number): string {
  if (!markdown || delta === 0) return markdown;
  const lines = markdown.split('\n');
  let activeFenceChar: '`' | '~' | null = null;
  let activeFenceLen = 0;

  return lines
    .map((line) => {
      const fenceMatch = line.match(/^\s*(`{3,}|~{3,})/);
      if (fenceMatch) {
        const marker = fenceMatch[1];
        const markerChar = marker[0] as '`' | '~';
        if (!activeFenceChar) {
          activeFenceChar = markerChar;
          activeFenceLen = marker.length;
        } else if (activeFenceChar === markerChar && marker.length >= activeFenceLen) {
          activeFenceChar = null;
          activeFenceLen = 0;
        }
        return line;
      }

      if (activeFenceChar) return line;

      return line.replace(/^(#{1,6})(\s+)/, (_m, hashes: string, space: string) => {
        const nextLevel = Math.min(6, Math.max(1, hashes.length + delta));
        return `${'#'.repeat(nextLevel)}${space}`;
      });
    })
    .join('\n');
}

/**
 * Extracts clean AI-readable Markdown body from a note, falling back to plain text.
 */
export function formatNoteBodyForAi(note: Note): string {
  const fromHtml = note.contentHtml ? cleanMarkdownForAi(htmlToMarkdown(note.contentHtml)) : '';
  if (fromHtml) return fromHtml;
  const fromPlain = cleanMarkdownForAi(note.contentPlain || '');
  return fromPlain || '(無內文)';
}

/**
 * Estimates rough LLM token count for mixed CJK and Latin text.
 */
export function estimateTokensForText(text: string): number {
  if (!text) return 0;
  const cjkMatches = text.match(CJK_CHAR_RE);
  const cjkCount = cjkMatches ? cjkMatches.length : 0;
  const otherCount = Math.max(0, text.length - cjkCount);
  return Math.ceil(cjkCount * 1.2 + otherCount / 4);
}

/**
 * Computes note count, character length, estimated tokens, and recommended upload mode.
 */
export function computeAiBundleStats(text: string, noteCount: number): AiBundleStats {
  const charCount = text.length;
  const estimatedTokens = estimateTokensForText(text);
  const sizeLevel: AiBundleStats['sizeLevel'] =
    charCount > 60000 ? 'very-long' : charCount > 15000 ? 'long' : 'ideal';
  return { noteCount, charCount, estimatedTokens, sizeLevel };
}

function formatIsoDate(value?: string | null): string {
  if (!value) return '';
  const match = value.match(/^(\d{4}-\d{2}-\d{2})/);
  if (match) return match[1];
  const parsed = new Date(value);
  if (Number.isNaN(parsed.getTime())) return value;
  return parsed.toISOString().slice(0, 10);
}

function resolveNotebookName(note: Note, notebookPathMap?: Map<string, string>): string {
  if (!note.notebookId) return '未分類';
  return notebookPathMap?.get(note.notebookId) || '未分類';
}

function getPromptPrefix(presetId: AiPromptPresetId): string {
  const preset = AI_PROMPT_PRESETS.find((item) => item.id === presetId);
  return preset && preset.prompt ? `${preset.prompt}\n\n---\n\n` : '';
}

/**
 * Formats one or more notes into structured Markdown optimized for AI consumption.
 */
export function formatNotesForAi(notes: readonly Note[], options: AiExportOptions): string {
  if (notes.length === 0) return '';

  const prefix = getPromptPrefix(options.promptPreset);

  if (notes.length === 1) {
    const note = notes[0];
    const title = note.title.trim() || '未命名筆記';
    const parts: string[] = [`# ${title}`];

    if (options.includeMetadata) {
      const meta: string[] = [`- 筆記本：${resolveNotebookName(note, options.notebookPathMap)}`];
      if (note.tags.length > 0) {
        meta.push(`- 標籤：${note.tags.map((t) => `#${t.name}`).join(' ')}`);
      }
      const updated = formatIsoDate(note.updatedAt);
      if (updated) {
        meta.push(`- 更新時間：${updated}`);
      }
      if (note.sourceUrl?.trim()) {
        meta.push(`- 來源：${note.sourceUrl.trim()}`);
      }
      parts.push(meta.join('\n'));
    }

    parts.push(formatNoteBodyForAi(note));
    return `${prefix}${parts.join('\n\n')}`;
  }

  const exportedDate = formatIsoDate(options.exportedDate) || formatIsoDate(new Date().toISOString());
  const headerLines = [
    `# myNote 知識包：${options.scopeLabel}`,
    '',
    `- 筆記數量：${notes.length} 篇`,
    `- 匯出時間：${exportedDate}`,
  ];

  const sections: string[] = [headerLines.join('\n')];

  if (options.includeToc) {
    const tocLines = notes.map((note, idx) => {
      const title = note.title.trim() || '未命名筆記';
      const updated = formatIsoDate(note.updatedAt);
      return updated ? `${idx + 1}. ${title}（${updated}）` : `${idx + 1}. ${title}`;
    });
    sections.push(`## 目錄\n\n${tocLines.join('\n')}`);
  }

  const noteBlocks = notes.map((note, idx) => {
    const title = note.title.trim() || '未命名筆記';
    const lines: string[] = [`## ${idx + 1}. ${title}`];

    if (options.includeMetadata) {
      const metaFields: string[] = [
        `筆記本：${resolveNotebookName(note, options.notebookPathMap)}`,
      ];
      if (note.tags.length > 0) {
        metaFields.push(`標籤：${note.tags.map((t) => `#${t.name}`).join(' ')}`);
      }
      const updated = formatIsoDate(note.updatedAt);
      if (updated) {
        metaFields.push(`更新：${updated}`);
      }
      if (note.sourceUrl?.trim()) {
        metaFields.push(`來源：${note.sourceUrl.trim()}`);
      }
      lines.push('', `> ${metaFields.join(' ｜ ')}`);
    }

    const shiftedBody = shiftMarkdownHeadings(formatNoteBodyForAi(note), 2);
    lines.push('', shiftedBody);
    return lines.join('\n');
  });

  sections.push(noteBlocks.join('\n\n---\n\n'));
  return `${prefix}${sections.join('\n\n---\n\n')}`;
}

function sanitizeFilenameSegment(name: string, fallback: string): string {
  const cleaned = (name.trim() || fallback).replace(/[\\/:*?"<>|]/g, '_');
  return cleaned || fallback;
}

/**
 * Generates a clean default Markdown filename for an AI knowledge bundle.
 */
export function buildAiExportFilename(
  scope: AiShareScope,
  includeSubNotebooks = true,
): string {
  switch (scope.kind) {
    case 'note':
      return `${sanitizeFilenameSegment(scope.title, '未命名筆記')}-AI.md`;
    case 'notebook': {
      const suffix = includeSubNotebooks ? '-AI知識包' : '-單層-AI知識包';
      return `myNote-${sanitizeFilenameSegment(scope.name, '筆記本')}${suffix}.md`;
    }
    case 'tag':
      return `myNote-標籤_${sanitizeFilenameSegment(scope.name, '標籤')}-AI知識包.md`;
    case 'selection':
      return `myNote-${sanitizeFilenameSegment(scope.label, '精選筆記')}-AI知識包.md`;
  }
}

/**
 * Saves an AI Markdown bundle to disk via Tauri file dialog.
 */
export async function exportAiBundleToFile(
  content: string,
  defaultFilename: string,
): Promise<boolean> {
  const filePath = await save({
    title: '匯出 AI 知識包 (.md)',
    defaultPath: defaultFilename,
    filters: [{ name: 'Markdown 檔案', extensions: ['md', 'markdown'] }],
  });
  if (!filePath) return false;
  await writeTextFile(filePath, content);
  return true;
}
