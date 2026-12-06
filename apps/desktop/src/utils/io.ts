import { open, save } from '@tauri-apps/plugin-dialog';
import { writeTextFile } from '@tauri-apps/plugin-fs';
import type { EditorMode, Note } from '@mynote/shared';
import { readImportTextFile } from '@/api/tauri';
import {
  htmlToMarkdown,
  htmlToPlainText,
  markdownToHtml,
  sanitizeHtml,
  toWebviewMediaUrl,
} from '@/utils/content';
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
  isPinned?: boolean;
  sourceFilePath?: string;
}

export interface ImportSelectionResult {
  upnxPaths: string[];
  enexPaths: string[];
  pdfPaths: string[];
  imagePaths: string[];
  notes: ImportedNotePayload[];
}

const IMPORT_IMAGE_EXTENSIONS = [
  'png',
  'jpg',
  'jpeg',
  'gif',
  'webp',
  'bmp',
  'tif',
  'tiff',
  'svg',
  'avif',
  'heic',
  'heif',
  'ico',
];

function isImportImagePath(lowerPath: string): boolean {
  const dot = lowerPath.lastIndexOf('.');
  if (dot < 0) return false;
  return IMPORT_IMAGE_EXTENSIONS.includes(lowerPath.slice(dot + 1));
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

/**
 * Renders the note into an off-screen print sheet and triggers the native OS Print / Save-as-PDF dialog.
 */
export async function exportNoteToPdf(note: Note): Promise<boolean> {
  if (typeof document === 'undefined' || typeof window === 'undefined') {
    return false;
  }

  document.getElementById('mynote-print-sheet')?.remove();

  const sheet = document.createElement('div');
  sheet.id = 'mynote-print-sheet';

  const titleEl = document.createElement('h1');
  titleEl.className = 'mynote-print-title';
  titleEl.textContent = note.title.trim() || '未命名筆記';
  sheet.appendChild(titleEl);

  if (note.sourceUrl || note.tags.length > 0) {
    const metaEl = document.createElement('div');
    metaEl.className = 'mynote-print-meta';
    const metaParts: string[] = [];
    if (note.tags.length > 0) {
      metaParts.push(note.tags.map((t) => `#${t.name}`).join(' '));
    }
    if (note.sourceUrl) {
      metaParts.push(`來源：${note.sourceUrl}`);
    }
    metaEl.textContent = metaParts.join(' · ');
    sheet.appendChild(metaEl);
  }

  const bodyEl = document.createElement('div');
  bodyEl.className = 'mynote-print-body';
  bodyEl.innerHTML = sanitizeHtml(note.contentHtml);

  for (const img of Array.from(bodyEl.querySelectorAll('img'))) {
    const rawSrc = img.getAttribute('src');
    if (rawSrc) {
      img.setAttribute('src', toWebviewMediaUrl(rawSrc));
    }
    img.setAttribute('loading', 'eager');
  }

  sheet.appendChild(bodyEl);
  document.body.appendChild(sheet);

  const imgs = Array.from(sheet.querySelectorAll('img'));
  if (imgs.length > 0) {
    await Promise.race([
      Promise.all(
        imgs.map(
          (img) =>
            new Promise<void>((resolve) => {
              if (img.complete) {
                resolve();
                return;
              }
              img.addEventListener('load', () => resolve(), { once: true });
              img.addEventListener('error', () => resolve(), { once: true });
            }),
        ),
      ),
      new Promise<void>((resolve) => setTimeout(resolve, 3000)),
    ]);
  }

  const prevTitle = document.title;
  document.title = sanitizeFilename(note.title);

  const cleanup = () => {
    sheet.remove();
    document.title = prevTitle;
  };
  window.addEventListener('afterprint', cleanup, { once: true });

  try {
    window.print();
  } catch (err) {
    window.removeEventListener('afterprint', cleanup);
    cleanup();
    throw err;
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

/**
 * Parses explicit local file paths (`.upnx`, `.md`, `.html`, `.enex`, `.txt`) into import payloads.
 */
export async function parseImportFilePaths(
  rawPaths: string[],
): Promise<ImportSelectionResult> {
  const paths = rawPaths.map(normalizeFilePathInput).filter(Boolean);
  const upnxPaths: string[] = [];
  const enexPaths: string[] = [];
  const pdfPaths: string[] = [];
  const imagePaths: string[] = [];
  const notes: ImportedNotePayload[] = [];

  for (const path of paths) {
    const lower = path.toLowerCase();
    if (lower.endsWith('.upnx')) {
      upnxPaths.push(path);
      continue;
    }

    if (lower.endsWith('.enex')) {
      enexPaths.push(path);
      continue;
    }

    if (lower.endsWith('.pdf')) {
      pdfPaths.push(path);
      continue;
    }

    if (isImportImagePath(lower)) {
      imagePaths.push(path);
      continue;
    }

    const raw = await readImportTextFile(path);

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

  return { upnxPaths, enexPaths, pdfPaths, imagePaths, notes };
}

/**
 * Opens a multi-file picker for UpNote `.upnx` backups, Markdown, HTML, plain text, Evernote `.enex`, PDF, or image files.
 */
export async function importNotesFromFiles(): Promise<ImportSelectionResult> {
  const selected = await open({
    title: '匯入筆記（UpNote .upnx / Markdown / HTML / Evernote .enex / PDF / 圖片 / 純文字）',
    multiple: true,
    filters: [
      {
        name: '支援的筆記、備份與圖片檔',
        extensions: [
          'upnx',
          'md',
          'markdown',
          'html',
          'htm',
          'txt',
          'enex',
          'pdf',
          ...IMPORT_IMAGE_EXTENSIONS,
        ],
      },
    ],
  });

  if (!selected) return { upnxPaths: [], enexPaths: [], pdfPaths: [], imagePaths: [], notes: [] };
  const paths = Array.isArray(selected) ? selected : [selected];
  return parseImportFilePaths(paths);
}
