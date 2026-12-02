import { open, save } from '@tauri-apps/plugin-dialog';
import { writeTextFile } from '@tauri-apps/plugin-fs';
import type { EditorMode, Note } from '@mynote/shared';
import { readImportTextFile } from '@/api/tauri';
import {
  htmlToMarkdown,
  htmlToPlainText,
  markdownToHtml,
  sanitizeHtml,
} from '@/utils/content';
import { parseEnexXml, type EnexResource } from '@/utils/enex';
import { parseMarkdownFrontmatter } from '@/utils/frontmatter';

export interface ImportedNotePayload {
  title: string;
  contentHtml: string;
  contentPlain: string;
  editorMode: EditorMode;
  sourceUrl?: string | null;
  tags?: string[];
  createdAt?: string;
  updatedAt?: string;
  notebookName?: string;
  fallbackNotebookName?: string;
  isPinned?: boolean;
  sourceFilePath?: string;
  enexResources?: EnexResource[];
}

export interface ImportSelectionResult {
  upnxPaths: string[];
  notes: ImportedNotePayload[];
  enexFileCount: number;
}

function sanitizeFilename(name: string): string {
  return (name.trim() || '未命名筆記').replace(/[\\/:*?"<>|]/g, '_');
}

function extractTitleFromFilename(path: string): string {
  const base = path.split(/[/\\]/).pop() ?? '匯入的筆記';
  return base.replace(/\.[^.]+$/, '') || '匯入的筆記';
}

function escapeHtmlText(text: string): string {
  return text
    .replaceAll('&', '&amp;')
    .replaceAll('<', '&lt;')
    .replaceAll('>', '&gt;')
    .replaceAll('"', '&quot;');
}

/**
 * Exports a single note to Markdown or self-contained HTML via Tauri file dialog.
 */
export async function exportNoteToFile(
  note: Note,
  format: 'markdown' | 'html',
): Promise<boolean> {
  const safeTitle = sanitizeFilename(note.title);
  const ext = format === 'markdown' ? 'md' : 'html';
  const filePath = await save({
    title: format === 'markdown' ? '匯出為 Markdown' : '匯出為 HTML',
    defaultPath: `${safeTitle}.${ext}`,
    filters: [
      format === 'markdown'
        ? { name: 'Markdown 檔案', extensions: ['md', 'markdown'] }
        : { name: 'HTML 網頁檔案', extensions: ['html', 'htm'] },
    ],
  });

  if (!filePath) return false;

  if (format === 'markdown') {
    const bodyMd = htmlToMarkdown(note.contentHtml);
    const titleHeader = note.title.trim() ? `# ${note.title.trim()}\n\n` : '';
    const tagsFooter =
      note.tags.length > 0
        ? `\n\n---\n標籤：${note.tags.map((t) => `#${t.name}`).join(' ')}\n`
        : '';
    await writeTextFile(filePath, `${titleHeader}${bodyMd}${tagsFooter}`);
  } else {
    const title = note.title.trim() || '未命名筆記';
    const cleanBody = sanitizeHtml(note.contentHtml);
    const documentHtml = `<!doctype html>
<html lang="zh-Hant">
<head>
  <meta charset="utf-8" />
  <meta name="viewport" content="width=device-width, initial-scale=1" />
  <title>${escapeHtmlText(title)}</title>
  <style>
    body { max-width: 780px; margin: 2.5rem auto; padding: 0 1.25rem; font-family: system-ui, -apple-system, sans-serif; line-height: 1.7; color: #18181b; }
    pre { background: #18181b; color: #f4f4f5; padding: 1rem; border-radius: 8px; overflow-x: auto; }
    code { font-family: ui-monospace, monospace; }
    blockquote { border-left: 3px solid #6366f1; padding-left: 1rem; color: #52525b; margin-left: 0; }
    table { border-collapse: collapse; width: 100%; }
    th, td { border: 1px solid #d4d4d8; padding: 0.5rem 0.75rem; text-align: left; }
    th { background: #f4f4f5; }
  </style>
</head>
<body>
  <h1>${escapeHtmlText(title)}</h1>
  ${cleanBody}
</body>
</html>`;
    await writeTextFile(filePath, documentHtml);
  }

  return true;
}

function normalizeFilePathInput(raw: string): string {
  const trimmed = raw.trim();
  if (
    (trimmed.startsWith('"') && trimmed.endsWith('"') && trimmed.length >= 2) ||
    (trimmed.startsWith("'") && trimmed.endsWith("'") && trimmed.length >= 2)
  ) {
    return trimmed.slice(1, -1).trim();
  }
  return trimmed;
}

function extractNotebookNameFromEnexPath(path: string): string | undefined {
  const base = path.split(/[/\\]/).pop()?.trim() ?? '';
  const name = base.replace(/\.enex$/i, '').trim();
  return name || undefined;
}

/**
 * Parses explicit local file paths (`.upnx`, `.md`, `.html`, `.enex`, `.txt`) into import payloads.
 */
export async function parseImportFilePaths(
  rawPaths: string[],
): Promise<ImportSelectionResult> {
  const paths = rawPaths.map(normalizeFilePathInput).filter(Boolean);
  const upnxPaths: string[] = [];
  const notes: ImportedNotePayload[] = [];
  let enexFileCount = 0;

  for (const path of paths) {
    const lower = path.toLowerCase();
    if (lower.endsWith('.upnx')) {
      upnxPaths.push(path);
      continue;
    }

    const raw = await readImportTextFile(path);

    if (lower.endsWith('.enex')) {
      enexFileCount += 1;
      const fallbackNotebookName = extractNotebookNameFromEnexPath(path);
      const enexNotes = parseEnexXml(raw);
      for (const en of enexNotes) {
        notes.push({
          title: en.title,
          contentHtml: en.contentHtml,
          contentPlain: en.contentPlain,
          editorMode: 'wysiwyg',
          sourceUrl: en.sourceUrl,
          tags: en.tags,
          createdAt: en.createdAt,
          updatedAt: en.updatedAt,
          fallbackNotebookName,
          enexResources: en.resources,
        });
      }
      continue;
    }

    let title = extractTitleFromFilename(path);
    let contentHtml = '';
    let editorMode: EditorMode = 'wysiwyg';
    let tags: string[] | undefined;
    let createdAt: string | undefined;
    let updatedAt: string | undefined;
    let notebookName: string | undefined;
    let isPinned: boolean | undefined;
    let sourceUrl: string | null | undefined;
    let sourceFilePath: string | undefined;

    if (lower.endsWith('.html') || lower.endsWith('.htm')) {
      const doc = new DOMParser().parseFromString(raw, 'text/html');
      const docTitle = doc.querySelector('title')?.textContent?.trim();
      if (docTitle) title = docTitle;
      contentHtml = sanitizeHtml(doc.body.innerHTML);
      editorMode = 'html';
    } else if (lower.endsWith('.md') || lower.endsWith('.markdown')) {
      const fm = parseMarkdownFrontmatter(raw);
      let bodyMd = fm.body;
      const headingMatch = bodyMd.match(/^\s*#\s+(.+)\r?\n/);

      if (fm.title) {
        title = fm.title;
        if (headingMatch && headingMatch[1].trim() === fm.title.trim()) {
          bodyMd = bodyMd.slice(headingMatch[0].length);
        }
      } else if (headingMatch) {
        title = headingMatch[1].trim();
        bodyMd = bodyMd.slice(headingMatch[0].length);
      }

      if (fm.tags.length > 0) tags = fm.tags;
      createdAt = fm.createdAt;
      updatedAt = fm.updatedAt;
      notebookName = fm.notebookName;
      isPinned = fm.isPinned;
      sourceUrl = fm.sourceUrl ?? null;
      sourceFilePath = path;
      contentHtml = markdownToHtml(bodyMd);
      editorMode = 'markdown';
    } else {
      const escaped = escapeHtmlText(raw).replace(/\r?\n/g, '<br>');
      contentHtml = sanitizeHtml(`<p>${escaped}</p>`);
      editorMode = 'wysiwyg';
    }

    notes.push({
      title,
      contentHtml,
      contentPlain: htmlToPlainText(contentHtml),
      editorMode,
      sourceUrl,
      tags,
      createdAt,
      updatedAt,
      notebookName,
      isPinned,
      sourceFilePath,
    });
  }

  return { upnxPaths, notes, enexFileCount };
}

/**
 * Opens a multi-file picker for UpNote `.upnx` backups, Markdown, HTML, plain text, or Evernote `.enex` files.
 */
export async function importNotesFromFiles(): Promise<ImportSelectionResult> {
  const selected = await open({
    title: '匯入筆記（UpNote .upnx / Markdown / HTML / Evernote .enex / 純文字）',
    multiple: true,
    filters: [
      {
        name: '支援的筆記與備份檔',
        extensions: ['upnx', 'md', 'markdown', 'html', 'htm', 'txt', 'enex'],
      },
    ],
  });

  if (!selected) return { upnxPaths: [], notes: [], enexFileCount: 0 };
  const paths = Array.isArray(selected) ? selected : [selected];
  return parseImportFilePaths(paths);
}
