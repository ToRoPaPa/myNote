<script setup lang="ts">
import {
  computed,
  defineAsyncComponent,
  nextTick,
  onBeforeUnmount,
  onMounted,
  ref,
  watch,
} from 'vue';
import { open as openFileDialog, save } from '@tauri-apps/plugin-dialog';
import { open as openExternalUrl } from '@tauri-apps/plugin-shell';
import { getCurrentWebview } from '@tauri-apps/api/webview';
import type { AttachmentWithUrl, EditorMode, NoteRevision } from '@mynote/shared';
import {
  CaseSensitive,
  Check,
  ChevronDown,
  ChevronRight,
  ChevronUp,
  Code2,
  Columns2,
  Download,
  ExternalLink,
  FileText,
  Folder,
  History,
  Inbox,
  ListTree,
  Maximize2,
  Minimize2,
  PanelLeft,
  Pin,
  PinOff,
  Plus,
  Printer,
  RotateCcw,
  Search,
  Sparkles,
  Trash2,
  X,
} from 'lucide-vue-next';
import { deleteAttachment as deleteAttachmentApi, exportAttachmentToPath } from '@/api/tauri';
import { useNotesStore } from '@/stores/notes';
import { useUiStore } from '@/stores/ui';
import {
  extractInlineMediaHashes,
  htmlToMarkdown,
  markdownToHtml,
  removeMediaImagesFromHtml,
  resolveMediaUrlsForWebview,
  sanitizeHtml,
} from '@/utils/content';
import {
  extractHeadingsFromHtml,
  findHtmlHeadingLine,
  findMarkdownHeadingLine,
  type HeadingOutlineItem,
} from '@/utils/editorTools';
import { exportNoteToFile, exportNoteToPdf } from '@/utils/io';
import type { AiShareScope } from '@/utils/aiExport';
import { clipboardFilename } from '@/utils/clipboard';
import WysiwygEditor from './WysiwygEditor.vue';
import RevisionModal from './RevisionModal.vue';
import AttachmentBar from './AttachmentBar.vue';
import ImageLightbox from './ImageLightbox.vue';

const PdfReader = defineAsyncComponent(() => import('./PdfReader.vue'));
const SourceEditor = defineAsyncComponent(() => import('./SourceEditor.vue'));

const emit = defineEmits<{
  requestDeletePermanent: [id: string, title: string];
  requestLink: [initialHref: string, apply: (href: string) => void];
  requestShareAi: [scope: AiShareScope];
}>();

const notesStore = useNotesStore();
const uiStore = useUiStore();

// A PDF import links its original attachment in the note, so the default view
// survives sync without changing the note schema or existing editor modes.
const pdfStartPage = ref(1);
const pdfSelection = ref<string | null | undefined>(undefined);
watch(() => notesStore.activeNote?.id, () => { pdfSelection.value = undefined; pdfStartPage.value = 1; }, { flush: 'sync' });
const pdfAttachments = computed(() => notesStore.activeAttachments.filter(
  (att) => att.noteId === notesStore.activeNote?.id && att.mimeType === 'application/pdf',
));
const selectedPdf = computed(() => pdfAttachments.value.find((att) =>
  pdfSelection.value === undefined
    ? notesStore.activeNote?.contentHtml === `<p><a href="${att.mediaUrl}">PDF 原檔</a></p>`
    : att.id === pdfSelection.value,
));

interface SourceEditorExpose {
  insertText: (text: string) => void;
  setSearch: (
    query: string,
    caseSensitive: boolean,
    activeIndex?: number,
  ) => { total: number; activeIndex: number };
  stepSearch: (delta: 1 | -1) => { total: number; activeIndex: number };
  replaceCurrent: (
    replacement: string,
  ) => { total: number; activeIndex: number; replaced: number };
  replaceAll: (
    replacement: string,
  ) => { total: number; activeIndex: number; replaced: number };
  scrollToLine: (lineNumber: number) => void;
}

const wysiwygRef = ref<InstanceType<typeof WysiwygEditor> | null>(null);
const sourceEditorRef = ref<SourceEditorExpose | null>(null);
const htmlPreviewEl = ref<HTMLDivElement | null>(null);
const findInputEl = ref<HTMLInputElement | null>(null);
const modeVersion = ref(0);
const sourceDraft = ref('');
const htmlSplitPreview = ref(true);

const findOpen = ref(false);
const replaceExpanded = ref(false);
const findQuery = ref('');
const replaceText = ref('');
const findCaseSensitive = ref(false);
const findTotal = ref(0);
const findActiveIndex = ref(0);

const newTagInput = ref('');
const showTagDropdown = ref(false);

const revisionsOpen = ref(false);
const revisionsLoading = ref(false);
const revisions = ref<NoteRevision[]>([]);

const lightboxSrc = ref<string | null>(null);
const lightboxAlt = ref<string>('');

const notebookMenuOpen = ref(false);
const notebookMenuEl = ref<HTMLDivElement | null>(null);
const exportMenuOpen = ref(false);
const exportMenuEl = ref<HTMLDivElement | null>(null);
const isDragOver = ref(false);
const pendingRemovedHashes = ref<Set<string>>(new Set());

interface PendingAttachmentRemoval {
  noteId: string;
  attachmentIds: string[];
  timer: ReturnType<typeof setTimeout>;
}
const pendingRemoveTimers = new Map<string, PendingAttachmentRemoval>();
let unlistenDragDrop: (() => void) | null = null;

const inlineImageHashes = computed(() =>
  extractInlineMediaHashes(notesStore.activeNote?.contentHtml ?? ''),
);

const visibleAttachments = computed(() =>
  notesStore.activeAttachments.filter((att) => {
    if (!att.mimeType.startsWith('image/')) return true;
    const hash = att.sha256.toLowerCase();
    return !inlineImageHashes.value.has(hash) && !pendingRemovedHashes.value.has(hash);
  }),
);

const activeNotebookLabel = computed(() => {
  const nbId = notesStore.activeNote?.notebookId;
  if (!nbId) return '未分類';
  const match = notesStore.flatNotebookOptions.find((o) => o.id === nbId);
  return match ? match.label.trim() : '未分類';
});

function handleOutsideMenuClick(event: MouseEvent) {
  const target = event.target as Node;
  if (
    notebookMenuOpen.value &&
    notebookMenuEl.value &&
    !notebookMenuEl.value.contains(target)
  ) {
    notebookMenuOpen.value = false;
  }
  if (
    exportMenuOpen.value &&
    exportMenuEl.value &&
    !exportMenuEl.value.contains(target)
  ) {
    exportMenuOpen.value = false;
  }
}

onMounted(async () => {
  window.addEventListener('mousedown', handleOutsideMenuClick);
  try {
    unlistenDragDrop = await getCurrentWebview().onDragDropEvent((event) => {
      if (event.payload.type === 'enter' || event.payload.type === 'over') {
        if (
          notesStore.activeNote &&
          !notesStore.activeNote.isTrashed &&
          !selectedPdf.value &&
          !uiStore.appLocked &&
          !document.querySelector('dialog[open]')
        ) {
          isDragOver.value = true;
        }
      } else if (event.payload.type === 'leave') {
        isDragOver.value = false;
      } else if (event.payload.type === 'drop') {
        isDragOver.value = false;
        if (
          notesStore.activeNote &&
          !notesStore.activeNote.isTrashed &&
          !selectedPdf.value &&
          !uiStore.appLocked &&
          !document.querySelector('dialog[open]') &&
          event.payload.paths.length > 0
        ) {
          void attachLocalPaths(event.payload.paths);
        }
      }
    });
  } catch {
    // Ignore outside Tauri runtime
  }
});

onBeforeUnmount(() => {
  window.removeEventListener('mousedown', handleOutsideMenuClick);
  unlistenDragDrop?.();
  unlistenDragDrop = null;
  for (const entry of pendingRemoveTimers.values()) {
    clearTimeout(entry.timer);
    void deleteAttachmentsById(entry.noteId, entry.attachmentIds);
  }
  pendingRemoveTimers.clear();
});

async function deleteAttachmentsById(noteId: string, attachmentIds: string[]) {
  for (const attId of attachmentIds) {
    try {
      if (notesStore.activeNote?.id === noteId) {
        await notesStore.removeAttachment(attId);
      } else {
        await deleteAttachmentApi(attId);
      }
    } catch {
      // Ignore already-deleted attachments
    }
  }
}

function clearPendingHashRemoval(hash: string) {
  const existing = pendingRemoveTimers.get(hash);
  if (existing) {
    clearTimeout(existing.timer);
    pendingRemoveTimers.delete(hash);
  }
  if (pendingRemovedHashes.value.has(hash)) {
    const next = new Set(pendingRemovedHashes.value);
    next.delete(hash);
    pendingRemovedHashes.value = next;
  }
}

watch(
  () => notesStore.activeNote?.id,
  () => {
    pendingRemovedHashes.value = new Set();
  },
);

watch(inlineImageHashes, (hashes) => {
  const activeId = notesStore.activeNote?.id;
  if (!activeId) return;
  for (const [hash, entry] of pendingRemoveTimers.entries()) {
    if (entry.noteId === activeId && hashes.has(hash)) {
      clearPendingHashRemoval(hash);
    }
  }
});

const currentMode = computed<EditorMode>(
  () => notesStore.activeNote?.editorMode ?? 'wysiwyg',
);

const noteKey = computed(() =>
  notesStore.activeNote
    ? `${notesStore.activeNote.id}:${currentMode.value}:${modeVersion.value}`
    : 'empty',
);

const sanitizedHtmlPreview = computed(() =>
  resolveMediaUrlsForWebview(
    sanitizeHtml(
      currentMode.value === 'html'
        ? sourceDraft.value
        : (notesStore.activeNote?.contentHtml ?? ''),
    ),
  ),
);

const outlineHeadings = computed<HeadingOutlineItem[]>(() =>
  extractHeadingsFromHtml(notesStore.activeNote?.contentHtml ?? ''),
);

function getActiveSearchTarget() {
  return currentMode.value === 'wysiwyg' ? wysiwygRef.value : sourceEditorRef.value;
}

function applySearchStats(res?: { total: number; activeIndex: number }) {
  findTotal.value = res?.total ?? 0;
  findActiveIndex.value = res?.activeIndex ?? 0;
}

function syncSearch(resetIndex = false) {
  if (!findOpen.value || !notesStore.activeNote) {
    wysiwygRef.value?.setSearch('', findCaseSensitive.value, 0);
    sourceEditorRef.value?.setSearch('', findCaseSensitive.value, 0);
    findTotal.value = 0;
    findActiveIndex.value = 0;
    return;
  }
  const target = getActiveSearchTarget();
  if (!target) {
    findTotal.value = 0;
    findActiveIndex.value = 0;
    return;
  }
  const res = target.setSearch(
    findQuery.value,
    findCaseSensitive.value,
    resetIndex ? 0 : findActiveIndex.value,
  );
  applySearchStats(res);
}

function stepFind(delta: 1 | -1) {
  const target = getActiveSearchTarget();
  if (!target) return;
  applySearchStats(target.stepSearch(delta));
}

function handleReplaceCurrent() {
  if (notesStore.activeNote?.isTrashed) return;
  const target = getActiveSearchTarget();
  if (!target || !findQuery.value) return;
  const res = target.replaceCurrent(replaceText.value);
  applySearchStats(res);
}

function handleReplaceAll() {
  if (notesStore.activeNote?.isTrashed) return;
  const target = getActiveSearchTarget();
  if (!target || !findQuery.value) return;
  const res = target.replaceAll(replaceText.value);
  applySearchStats(res);
  if (res.replaced > 0) {
    uiStore.showToast(`已取代 ${res.replaced} 處`, 'success');
  } else {
    uiStore.showToast('沒有符合的項目可取代');
  }
}

async function openFind(withReplace = false) {
  if (!notesStore.activeNote) return;
  findOpen.value = true;
  if (withReplace && !notesStore.activeNote.isTrashed) {
    replaceExpanded.value = true;
  }
  await nextTick();
  findInputEl.value?.focus();
  findInputEl.value?.select();
  syncSearch(false);
}

function closeFind() {
  findOpen.value = false;
  wysiwygRef.value?.setSearch('', findCaseSensitive.value, 0);
  sourceEditorRef.value?.setSearch('', findCaseSensitive.value, 0);
  findTotal.value = 0;
  findActiveIndex.value = 0;
}

function handleJumpToHeading(item: HeadingOutlineItem) {
  if (!notesStore.activeNote) return;
  if (currentMode.value === 'wysiwyg') {
    wysiwygRef.value?.scrollToHeading(item.domIndex);
    return;
  }
  if (currentMode.value === 'markdown') {
    const line = findMarkdownHeadingLine(sourceDraft.value, item);
    if (line) {
      sourceEditorRef.value?.scrollToLine(line);
    }
    return;
  }
  const line = findHtmlHeadingLine(sourceDraft.value, item);
  if (line) {
    sourceEditorRef.value?.scrollToLine(line);
  }
  if (htmlSplitPreview.value && htmlPreviewEl.value) {
    const headings = htmlPreviewEl.value.querySelectorAll('h1, h2, h3');
    const el = headings[item.domIndex];
    if (el instanceof HTMLElement) {
      el.scrollIntoView({ behavior: 'smooth', block: 'start' });
    }
  }
}

watch([findQuery, findCaseSensitive], () => {
  if (findOpen.value) {
    syncSearch(true);
  }
});

watch(
  [() => notesStore.activeNote?.id, currentMode, sourceEditorRef, wysiwygRef],
  async () => {
    if (!findOpen.value) return;
    await nextTick();
    syncSearch(true);
  },
);

defineExpose({ openFind, closeFind });

const availableTagsToAdd = computed(() => {
  if (!notesStore.activeNote) return [];
  const attachedIds = new Set(notesStore.activeNote.tags.map((t) => t.id));
  const filter = newTagInput.value.trim().toLowerCase();
  return notesStore.tags.filter(
    (t) =>
      !attachedIds.has(t.id) &&
      (!filter || t.name.toLowerCase().includes(filter)),
  );
});

async function retrySave() {
  try {
    await notesStore.flushPendingSave();
  } catch (err) {
    uiStore.showToast(`儲存失敗：${String(err)}`, 'error');
  }
}

const saveIndicator = computed(() => {
  switch (notesStore.saveState) {
    case 'saving':
      return {
        text: '儲存中…',
        dotCls: 'bg-amber-500 animate-pulse',
        textCls: 'text-amber-600 dark:text-amber-400',
      };
    case 'dirty':
      return {
        text: '尚未寫入',
        dotCls: 'bg-[var(--ink-muted)]',
        textCls: 'text-[var(--ink-muted)]',
      };
    case 'error':
      return {
        text: '儲存失敗',
        dotCls: 'bg-rose-500',
        textCls: 'text-rose-500',
      };
    default:
      return {
        text: '已儲存',
        dotCls: 'bg-[var(--accent-bookmark)]',
        textCls: 'text-[var(--ink-muted)]',
      };
  }
});

// Sync sourceDraft when switching active note or switching into markdown/html mode
watch(
  () => [notesStore.activeNote?.id, currentMode.value] as const,
  ([id, mode], prev) => {
    const [prevId, prevMode] = prev ?? [undefined, undefined];
    if (!notesStore.activeNote || !id) {
      sourceDraft.value = '';
      return;
    }
    if (id !== prevId || mode !== prevMode) {
      if (mode === 'markdown') {
        sourceDraft.value = htmlToMarkdown(notesStore.activeNote.contentHtml);
      } else if (mode === 'html') {
        sourceDraft.value = sanitizeHtml(notesStore.activeNote.contentHtml);
      }
    }
  },
  { immediate: true },
);

function switchMode(nextMode: EditorMode) {
  pdfSelection.value = null;
  if (!notesStore.activeNote || nextMode === currentMode.value) return;

  let nextHtml = notesStore.activeNote.contentHtml;
  if (currentMode.value === 'markdown') {
    nextHtml = markdownToHtml(sourceDraft.value);
  } else if (currentMode.value === 'html') {
    nextHtml = sanitizeHtml(sourceDraft.value);
  }

  if (nextMode === 'markdown') {
    sourceDraft.value = htmlToMarkdown(nextHtml);
  } else if (nextMode === 'html') {
    sourceDraft.value = sanitizeHtml(nextHtml);
  }

  modeVersion.value += 1;
  notesStore.updateActiveNoteDraft({
    contentHtml: nextHtml,
    editorMode: nextMode,
  });
}

function onSourceChange(val: string) {
  sourceDraft.value = val;
  if (!notesStore.activeNote) return;

  const nextHtml =
    currentMode.value === 'markdown' ? markdownToHtml(val) : sanitizeHtml(val);
  notesStore.updateActiveNoteDraft({ contentHtml: nextHtml });
}

function shareActiveNoteForAi() {
  if (!notesStore.activeNote) return;
  emit('requestShareAi', {
    kind: 'note',
    noteId: notesStore.activeNote.id,
    title: notesStore.activeNote.title || '未命名筆記',
  });
}

function onWysiwygChange(html: string) {
  notesStore.updateActiveNoteDraft({ contentHtml: html });
}

async function handleExport(format: 'markdown' | 'html' | 'pdf') {
  if (!notesStore.activeNote) return;
  try {
    await notesStore.flushPendingSave();
    if (format === 'pdf' && selectedPdf.value) {
      const original = selectedPdf.value;
      const path = await save({ title: '另存 PDF 原檔', defaultPath: original.filename });
      if (path) await exportAttachmentToPath(original.id, path);
      return;
    }
    if (format === 'pdf') {
      const ok = await exportNoteToPdf(notesStore.activeNote);
      if (ok) {
        uiStore.showToast('已開啟 PDF 列印／另存視窗', 'success');
      }
      return;
    }
    const ok = await exportNoteToFile(notesStore.activeNote, format);
    if (ok) {
      uiStore.showToast(
        format === 'markdown' ? '已匯出 Markdown 檔案' : '已匯出 HTML 檔案',
        'success',
      );
    }
  } catch (err) {
    uiStore.showToast(
      `匯出失敗：${err instanceof Error ? err.message : String(err)}`,
      'error',
    );
  }
}

async function openRevisions() {
  if (!notesStore.activeNote) return;
  revisionsOpen.value = true;
  revisionsLoading.value = true;
  try {
    await notesStore.flushPendingSave();
    revisions.value = await notesStore.fetchRevisions(notesStore.activeNote.id);
  } finally {
    revisionsLoading.value = false;
  }
}

async function createSnapshot() {
  const created = await notesStore.createRevisionSnapshot();
  if (created) {
    revisions.value = [created, ...revisions.value];
    uiStore.showToast('已建立版本快照', 'success');
  }
}

async function handleRestoreRevision(rev: NoteRevision) {
  await notesStore.restoreRevision(rev);
  modeVersion.value += 1;
  if (currentMode.value === 'markdown') {
    sourceDraft.value = htmlToMarkdown(rev.contentHtml);
  } else if (currentMode.value === 'html') {
    sourceDraft.value = sanitizeHtml(rev.contentHtml);
  }
  revisionsOpen.value = false;
  uiStore.showToast('已還原至選定版本', 'success');
}

async function removeTagFromNote(tagId: string) {
  if (!notesStore.activeNote) return;
  const remaining = notesStore.activeNote.tags
    .filter((t) => t.id !== tagId)
    .map((t) => t.id);
  await notesStore.setActiveNoteTags(remaining);
}

async function submitNewTag() {
  const val = newTagInput.value.trim();
  if (!val) return;
  await notesStore.attachOrCreateTagOnActiveNote(val);
  newTagInput.value = '';
  showTagDropdown.value = false;
}

async function selectExistingTag(name: string) {
  await notesStore.attachOrCreateTagOnActiveNote(name);
  newTagInput.value = '';
  showTagDropdown.value = false;
}

function showAttachSuccessToast(insertedImages: number, otherFiles: number) {
  if (insertedImages > 0 && otherFiles > 0) {
    uiStore.showToast(`已插入 ${insertedImages} 張圖片，另附加 ${otherFiles} 個檔案`, 'success');
  } else if (insertedImages === 1) {
    uiStore.showToast('已插入圖片至筆記', 'success');
  } else if (insertedImages > 1) {
    uiStore.showToast(`已插入 ${insertedImages} 張圖片至筆記`, 'success');
  } else if (otherFiles > 0) {
    uiStore.showToast(`已附加 ${otherFiles} 個檔案至本機`, 'success');
  }
}

async function attachLocalPaths(paths: string[]) {
  const note = notesStore.activeNote;
  if (!note || note.isTrashed || paths.length === 0) return;
  const origin = noteKey.value;
  let insertedImages = 0;
  let otherFiles = 0;
  try {
    for (const p of paths) {
      const att = await notesStore.uploadAttachmentFromPath(p);
      if (!att) continue;
      if (att.mimeType.startsWith('image/')) {
        if (noteKey.value === origin) {
          insertPastedImage(att);
        }
        insertedImages += 1;
      } else {
        otherFiles += 1;
      }
    }
    showAttachSuccessToast(insertedImages, otherFiles);
  } catch (err) {
    uiStore.showToast(
      `附加失敗：${err instanceof Error ? err.message : String(err)}`,
      'error',
    );
  }
}

async function handlePickAttachment() {
  if (!notesStore.activeNote || notesStore.activeNote.isTrashed) return;
  try {
    const selected = await openFileDialog({
      title: '選擇要附加的圖片或檔案',
      multiple: true,
    });
    if (!selected) return;
    const paths = Array.isArray(selected) ? selected : [selected];
    await attachLocalPaths(paths);
  } catch (err) {
    uiStore.showToast(
      `附加失敗：${err instanceof Error ? err.message : String(err)}`,
      'error',
    );
  }
}

async function handleAttachFiles(input: File[] | Promise<File[]>) {
  const note = notesStore.activeNote;
  if (!note || note.isTrashed) return;
  const origin = noteKey.value;
  let insertedImages = 0;
  let otherFiles = 0;
  try {
    const files = await input;
    if (files.length === 0) return;
    for (const file of files) {
      const bytes = new Uint8Array(await file.arrayBuffer());
      const attachment = await notesStore.uploadAttachmentBytes(
        note.id,
        file.name || clipboardFilename(file.type),
        bytes,
        file.type || undefined,
      );
      if (attachment.mimeType.startsWith('image/')) {
        if (noteKey.value === origin) {
          insertPastedImage(attachment);
        }
        insertedImages += 1;
      } else {
        otherFiles += 1;
      }
    }
    showAttachSuccessToast(insertedImages, otherFiles);
  } catch (err) {
    uiStore.showToast(
      `附件儲存失敗：${err instanceof Error ? err.message : String(err)}`,
      'error',
    );
  }
}

function insertPastedImage(attachment: AttachmentWithUrl) {
  if (currentMode.value === 'wysiwyg') {
    wysiwygRef.value?.insertImage(attachment.mediaUrl, attachment.filename);
    return;
  }
  if (currentMode.value === 'markdown') {
    const alt = attachment.filename.replace(/[\r\n]/g, ' ').replace(/[\\[\]]/g, '\\$&');
    sourceEditorRef.value?.insertText(`![${alt}](${attachment.mediaUrl})\n`);
    return;
  }
  const image = document.createElement('img');
  image.src = attachment.mediaUrl;
  image.alt = attachment.filename;
  sourceEditorRef.value?.insertText(`${image.outerHTML}\n`);
}

function handleInsertAttachmentImage(att: AttachmentWithUrl) {
  insertPastedImage(att);
  uiStore.showToast('已插入圖片至筆記內文', 'success');
}

function handleInsertAllAttachmentImages(atts: AttachmentWithUrl[]) {
  if (atts.length === 0) return;
  for (const att of atts) {
    insertPastedImage(att);
  }
  uiStore.showToast(`已插入 ${atts.length} 張圖片至筆記內文`, 'success');
}

async function handleInlineImageRemoved(sha256: string, immediate: boolean) {
  const note = notesStore.activeNote;
  if (!note) return;
  const hash = sha256.toLowerCase();
  if (!immediate && inlineImageHashes.value.has(hash)) return;

  const matchingIds = notesStore.activeAttachments
    .filter((att) => att.sha256.toLowerCase() === hash)
    .map((att) => att.id);
  if (matchingIds.length === 0) return;

  clearPendingHashRemoval(hash);

  if (immediate) {
    await deleteAttachmentsById(note.id, matchingIds);
    uiStore.showToast('已刪除圖片');
    return;
  }

  const next = new Set(pendingRemovedHashes.value);
  next.add(hash);
  pendingRemovedHashes.value = next;

  const capturedNoteId = note.id;
  const timer = setTimeout(() => {
    pendingRemoveTimers.delete(hash);
    if (notesStore.activeNote?.id === capturedNoteId && inlineImageHashes.value.has(hash)) {
      clearPendingHashRemoval(hash);
      return;
    }
    void deleteAttachmentsById(capturedNoteId, matchingIds).finally(() => {
      if (notesStore.activeNote?.id === capturedNoteId) {
        const cleaned = new Set(pendingRemovedHashes.value);
        cleaned.delete(hash);
        pendingRemovedHashes.value = cleaned;
      }
    });
  }, 3000);

  pendingRemoveTimers.set(hash, {
    noteId: capturedNoteId,
    attachmentIds: matchingIds,
    timer,
  });
}

async function handleRemoveAttachment(id: string) {
  const att = notesStore.activeAttachments.find((item) => item.id === id);
  await notesStore.removeAttachment(id);
  if (att && att.mimeType.startsWith('image/') && notesStore.activeNote) {
    const cleanedHtml = removeMediaImagesFromHtml(notesStore.activeNote.contentHtml, att.sha256);
    if (cleanedHtml !== notesStore.activeNote.contentHtml) {
      notesStore.updateActiveNoteDraft({ contentHtml: cleanedHtml });
      modeVersion.value += 1;
      if (currentMode.value === 'markdown') {
        sourceDraft.value = htmlToMarkdown(cleanedHtml);
      } else if (currentMode.value === 'html') {
        sourceDraft.value = sanitizeHtml(cleanedHtml);
      }
    }
  }
  uiStore.showToast('已移除附件');
}

function openPreviewImage(src: string, alt: string) {
  lightboxSrc.value = src;
  lightboxAlt.value = alt;
}

async function openSourceUrl(url: string) {
  if (url.startsWith('mynote://pdf/')) {
    const source = /^mynote:\/\/pdf\/([\w-]+)\/([\w-]+)\/(\d+)$/.exec(url);
    if (!source) return;
    try {
      await notesStore.selectNote(source[1]);
      if (!pdfAttachments.value.some((att) => att.id === source[2])) throw new Error('找不到 PDF 附件');
      pdfStartPage.value = Number(source[3]);
      pdfSelection.value = source[2];
    } catch (err) {
      uiStore.showToast(String(err), 'error');
    }
    return;
  }
  try {
    await openExternalUrl(url);
  } catch {
    window.open(url, '_blank', 'noopener,noreferrer');
  }
}
</script>

<template>
  <main class="relative flex-1 min-w-0 h-full flex flex-col bg-[var(--surface-editor)]">
    <div
      v-if="isDragOver"
      class="pointer-events-none absolute inset-2 z-40 flex items-center justify-center rounded-2xl border-2 border-dashed border-[var(--accent)] bg-[var(--accent-soft)]/80 backdrop-blur-xs"
    >
      <div class="rounded-xl bg-[var(--surface-elevated)] px-4 py-2.5 text-sm font-medium text-[var(--accent)] shadow-lg">
        放開以插入圖片或附加檔案到此筆記
      </div>
    </div>
    <!-- Top Header Bar -->
    <header class="h-11 shrink-0 border-b border-[var(--border-subtle)] px-3 flex items-center justify-between gap-2">
      <div class="flex items-center gap-1 min-w-0">
        <button
          type="button"
          class="rounded-lg p-1.5 text-[var(--ink-muted)] hover:bg-[var(--surface-hover)] hover:text-[var(--ink-primary)] transition cursor-pointer"
          :title="uiStore.sidebarCollapsed ? '展開側邊欄' : '收合側邊欄'"
          @click="uiStore.toggleSidebar()"
        >
          <PanelLeft class="h-4 w-4" />
        </button>

        <button
          type="button"
          class="rounded-lg p-1.5 transition cursor-pointer"
          :class="
            uiStore.focusMode
              ? 'bg-[var(--accent-soft)] text-[var(--accent)]'
              : 'text-[var(--ink-muted)] hover:bg-[var(--surface-hover)] hover:text-[var(--ink-primary)]'
          "
          :title="uiStore.focusMode ? '退出專注模式 (Ctrl+\\)' : '專注模式 (Ctrl+\\)'"
          @click="uiStore.toggleFocusMode()"
        >
          <Minimize2 v-if="uiStore.focusMode" class="h-4 w-4" />
          <Maximize2 v-else class="h-4 w-4" />
        </button>

        <!-- Notebook Selector -->
        <div
          v-if="notesStore.activeNote"
          ref="notebookMenuEl"
          class="relative ml-0.5"
        >
          <button
            type="button"
            class="inline-flex items-center gap-1.5 max-w-52 rounded-lg hover:bg-[var(--surface-hover)] px-2 py-1 text-xs text-[var(--ink-secondary)] hover:text-[var(--ink-primary)] transition cursor-pointer"
            title="所屬筆記本"
            @click="notebookMenuOpen = !notebookMenuOpen"
          >
            <Folder
              v-if="notesStore.activeNote.notebookId"
              class="h-3.5 w-3.5 shrink-0 text-[var(--accent)]"
            />
            <Inbox v-else class="h-3.5 w-3.5 shrink-0 text-[var(--ink-muted)]" />
            <span class="truncate">{{ activeNotebookLabel }}</span>
            <ChevronDown class="h-3 w-3 shrink-0 text-[var(--ink-muted)]" />
          </button>

          <div
            v-if="notebookMenuOpen"
            class="absolute left-0 top-full mt-1 z-30 w-56 max-h-64 overflow-y-auto rounded-xl border border-[var(--border-subtle)] bg-[var(--surface-elevated)] shadow-lg p-1 text-xs space-y-0.5"
          >
            <button
              type="button"
              class="w-full flex items-center justify-between gap-2 rounded-lg px-2.5 py-1.5 text-left text-[var(--ink-primary)] hover:bg-[var(--surface-hover)] cursor-pointer"
              @click="
                notesStore.moveActiveNoteToNotebook(null);
                notebookMenuOpen = false;
              "
            >
              <span class="flex items-center gap-1.5 truncate">
                <Inbox class="h-3.5 w-3.5 shrink-0 text-[var(--ink-muted)]" />
                <span>未分類</span>
              </span>
              <Check
                v-if="!notesStore.activeNote.notebookId"
                class="h-3.5 w-3.5 shrink-0 text-[var(--accent)]"
              />
            </button>

            <button
              v-for="opt in notesStore.flatNotebookOptions"
              :key="opt.id"
              type="button"
              class="w-full flex items-center justify-between gap-2 rounded-lg px-2.5 py-1.5 text-left text-[var(--ink-primary)] hover:bg-[var(--surface-hover)] cursor-pointer"
              @click="
                notesStore.moveActiveNoteToNotebook(opt.id);
                notebookMenuOpen = false;
              "
            >
              <span class="truncate">{{ opt.label }}</span>
              <Check
                v-if="notesStore.activeNote.notebookId === opt.id"
                class="h-3.5 w-3.5 shrink-0 text-[var(--accent)]"
              />
            </button>
          </div>
        </div>
      </div>

      <!-- Tri-Mode Switcher -->
      <div
        v-if="notesStore.activeNote"
        class="inline-flex items-center rounded-lg bg-[var(--surface-subtle)] p-0.5 text-xs"
      >
        <button
          v-if="pdfAttachments.length"
          type="button"
          class="rounded-md px-2.5 py-1 font-medium"
          :class="selectedPdf && 'bg-[var(--surface-elevated)] shadow-2xs'"
          @click="pdfSelection = (selectedPdf ?? pdfAttachments[0]).id"
        >PDF 原檔</button>
        <button
          type="button"
          class="rounded-md px-2.5 py-1 font-medium transition cursor-pointer"
          :class="
            !selectedPdf && currentMode === 'wysiwyg'
              ? 'bg-[var(--surface-elevated)] text-[var(--ink-primary)] shadow-2xs'
              : 'text-[var(--ink-muted)] hover:text-[var(--ink-primary)]'
          "
          title="一般編輯模式（直接排版）"
          @click="switchMode('wysiwyg')"
        >
          一般
        </button>
        <button
          type="button"
          class="rounded-md px-2.5 py-1 font-medium transition cursor-pointer"
          :class="
            !selectedPdf && currentMode === 'markdown'
              ? 'bg-[var(--surface-elevated)] text-[var(--ink-primary)] shadow-2xs'
              : 'text-[var(--ink-muted)] hover:text-[var(--ink-primary)]'
          "
          title="Markdown 語法模式"
          @click="switchMode('markdown')"
        >
          MD
        </button>
        <button
          type="button"
          class="rounded-md px-2.5 py-1 font-medium transition cursor-pointer"
          :class="
            !selectedPdf && currentMode === 'html'
              ? 'bg-[var(--surface-elevated)] text-[var(--ink-primary)] shadow-2xs'
              : 'text-[var(--ink-muted)] hover:text-[var(--ink-primary)]'
          "
          title="HTML 原始碼模式"
          @click="switchMode('html')"
        >
          HTML
        </button>
      </div>

      <!-- Right Actions & Save State -->
      <div v-if="notesStore.activeNote" class="flex items-center gap-0.5">
        <button
          v-if="notesStore.saveState === 'error'"
          type="button"
          class="mr-2 text-xs text-rose-500 underline cursor-pointer"
          @click="retrySave"
        >
          儲存失敗，重試
        </button>
        <span
          v-else
          class="mr-2 hidden sm:inline-flex items-center gap-1.5 text-[11px]"
          :class="saveIndicator.textCls"
        >
          <span class="h-1.5 w-1.5 rounded-full" :class="saveIndicator.dotCls" />
          {{ saveIndicator.text }}
        </span>

        <button
          v-if="currentMode === 'html'"
          type="button"
          class="rounded-lg p-1.5 transition cursor-pointer"
          :class="
            htmlSplitPreview
              ? 'bg-[var(--accent-soft)] text-[var(--accent)]'
              : 'text-[var(--ink-muted)] hover:bg-[var(--surface-hover)] hover:text-[var(--ink-primary)]'
          "
          title="切換 HTML 並排預覽"
          @click="htmlSplitPreview = !htmlSplitPreview"
        >
          <Columns2 class="h-4 w-4" />
        </button>

        <button
          type="button"
          class="rounded-lg p-1.5 transition cursor-pointer"
          :class="
            findOpen
              ? 'bg-[var(--accent-soft)] text-[var(--accent)]'
              : 'text-[var(--ink-muted)] hover:bg-[var(--surface-hover)] hover:text-[var(--ink-primary)]'
          "
          title="筆記內尋找／取代 (Ctrl+F)"
          @click="findOpen ? closeFind() : openFind(false)"
        >
          <Search class="h-4 w-4" />
        </button>

        <button
          type="button"
          class="rounded-lg p-1.5 transition cursor-pointer"
          :class="
            uiStore.outlineOpen
              ? 'bg-[var(--accent-soft)] text-[var(--accent)]'
              : 'text-[var(--ink-muted)] hover:bg-[var(--surface-hover)] hover:text-[var(--ink-primary)]'
          "
          title="切換右側大綱目錄"
          @click="uiStore.toggleOutline()"
        >
          <ListTree class="h-4 w-4" />
        </button>

        <button
          type="button"
          class="rounded-lg p-1.5 transition cursor-pointer"
          :class="
            notesStore.activeNote.isPinned
              ? 'bg-[var(--accent-soft)] text-[var(--accent)]'
              : 'text-[var(--ink-muted)] hover:bg-[var(--surface-hover)] hover:text-[var(--ink-primary)]'
          "
          :title="notesStore.activeNote.isPinned ? '取消釘選' : '釘選筆記'"
          @click="notesStore.togglePinActiveNote()"
        >
          <PinOff v-if="notesStore.activeNote.isPinned" class="h-4 w-4" />
          <Pin v-else class="h-4 w-4" />
        </button>

        <!-- History Snapshots -->
        <button
          type="button"
          class="rounded-lg p-1.5 text-[var(--ink-muted)] hover:bg-[var(--surface-hover)] hover:text-[var(--ink-primary)] transition cursor-pointer"
          title="版本歷史快照"
          @click="openRevisions()"
        >
          <History class="h-4 w-4" />
        </button>

        <!-- Export Menu -->
        <div ref="exportMenuEl" class="relative">
          <button
            type="button"
            class="rounded-lg p-1.5 transition cursor-pointer"
            :class="
              exportMenuOpen
                ? 'bg-[var(--accent-soft)] text-[var(--accent)]'
                : 'text-[var(--ink-muted)] hover:bg-[var(--surface-hover)] hover:text-[var(--ink-primary)]'
            "
            title="匯出筆記（Markdown / HTML / PDF）"
            @click="exportMenuOpen = !exportMenuOpen"
          >
            <Download class="h-4 w-4" />
          </button>

          <div
            v-if="exportMenuOpen"
            class="absolute right-0 top-full mt-1 z-30 w-48 rounded-xl border border-[var(--border-subtle)] bg-[var(--surface-elevated)] shadow-lg p-1 text-xs space-y-0.5"
          >
            <button
              type="button"
              class="w-full flex items-center gap-2 rounded-lg px-2.5 py-1.5 text-left text-[var(--ink-primary)] hover:bg-[var(--surface-hover)] cursor-pointer"
              @click="
                exportMenuOpen = false;
                handleExport('markdown');
              "
            >
              <FileText class="h-3.5 w-3.5 text-[var(--ink-muted)]" />
              <span>匯出為 Markdown (.md)</span>
            </button>

            <button
              type="button"
              class="w-full flex items-center gap-2 rounded-lg px-2.5 py-1.5 text-left text-[var(--ink-primary)] hover:bg-[var(--surface-hover)] cursor-pointer"
              @click="
                exportMenuOpen = false;
                handleExport('html');
              "
            >
              <Code2 class="h-3.5 w-3.5 text-[var(--ink-muted)]" />
              <span>匯出為 HTML (.html)</span>
            </button>

            <button
              type="button"
              class="w-full flex items-center gap-2 rounded-lg px-2.5 py-1.5 text-left text-[var(--ink-primary)] hover:bg-[var(--surface-hover)] cursor-pointer"
              @click="
                exportMenuOpen = false;
                handleExport('pdf');
              "
            >
              <Printer class="h-3.5 w-3.5 text-[var(--ink-muted)]" />
              <span>{{ selectedPdf ? '另存 PDF 原檔' : '匯出為 PDF (.pdf)' }}</span>
            </button>

            <div class="my-1 border-t border-[var(--border-subtle)]" />

            <button
              type="button"
              class="w-full flex items-center gap-2 rounded-lg px-2.5 py-1.5 text-left text-[var(--ink-primary)] hover:bg-[var(--surface-hover)] cursor-pointer"
              @click="
                exportMenuOpen = false;
                shareActiveNoteForAi();
              "
            >
              <Sparkles class="h-3.5 w-3.5 text-[var(--accent)]" />
              <span>給 AI 閱讀（複製 / 知識檔）</span>
            </button>
          </div>
        </div>

        <!-- Share for AI -->
        <button
          type="button"
          class="rounded-lg p-1.5 text-[var(--ink-muted)] hover:bg-[var(--surface-hover)] hover:text-[var(--accent)] transition cursor-pointer"
          title="給 AI 閱讀（ChatGPT / Gemini / Claude）"
          @click="shareActiveNoteForAi()"
        >
          <Sparkles class="h-4 w-4" />
        </button>

        <!-- Move to Trash -->
        <button
          v-if="!notesStore.activeNote.isTrashed"
          type="button"
          class="rounded-lg p-1.5 text-[var(--ink-muted)] hover:text-rose-500 hover:bg-rose-500/10 transition cursor-pointer"
          title="移至垃圾桶"
          @click="
            notesStore.trashActiveNote().then(() => uiStore.showToast('已移至垃圾桶'))
          "
        >
          <Trash2 class="h-4 w-4" />
        </button>
      </div>
    </header>

    <!-- Active Note Body -->
    <template v-if="notesStore.activeNote">
      <!-- Trashed Banner -->
      <div
        v-if="notesStore.activeNote.isTrashed"
        class="bg-rose-500/10 border-b border-[var(--border-subtle)] px-6 py-2 flex items-center justify-between text-xs text-rose-700 dark:text-rose-300"
      >
        <span>此筆記目前位於垃圾桶中，還原後即可繼續編輯與整理。</span>
        <div class="flex items-center gap-2">
          <button
            type="button"
            class="inline-flex items-center gap-1 rounded-lg bg-[var(--surface-elevated)] border border-[var(--border-subtle)] px-2.5 py-1 font-medium text-[var(--ink-primary)] hover:bg-[var(--surface-hover)] cursor-pointer"
            @click="
              notesStore
                .restoreActiveNote()
                .then(() => uiStore.showToast('已從垃圾桶還原筆記', 'success'))
            "
          >
            <RotateCcw class="h-3.5 w-3.5" />
            <span>還原筆記</span>
          </button>
          <button
            type="button"
            class="inline-flex items-center gap-1 rounded-lg bg-rose-600/90 px-2.5 py-1 font-medium text-white hover:bg-rose-600 cursor-pointer"
            @click="
              emit(
                'requestDeletePermanent',
                notesStore.activeNote.id,
                notesStore.activeNote.title || '未命名筆記',
              )
            "
          >
            <Trash2 class="h-3.5 w-3.5" />
            <span>永久刪除</span>
          </button>
        </div>
      </div>

      <!-- Title & Tags Header (Unified Editorial Sheet) -->
      <div class="px-8 pt-7 pb-3">
        <div class="max-w-4xl space-y-2.5">
          <input
            :value="notesStore.activeNote.title"
            :disabled="notesStore.activeNote.isTrashed"
            type="text"
            placeholder="未命名筆記"
            class="w-full bg-transparent text-[1.75rem] font-bold tracking-[-0.02em] leading-snug text-[var(--ink-primary)] placeholder:text-[var(--ink-muted)]/60 focus:outline-none"
            @input="
              notesStore.updateActiveNoteDraft({
                title: ($event.target as HTMLInputElement).value,
              })
            "
          />

          <!-- Source URL chip (Web Clipper / ENEX) -->
          <div v-if="notesStore.activeNote.sourceUrl" class="flex items-center">
            <button
              type="button"
              class="inline-flex items-center gap-1.5 max-w-full rounded-lg bg-[var(--surface-subtle)] hover:bg-[var(--surface-hover)] px-2.5 py-1 text-[11px] text-[var(--ink-secondary)] transition cursor-pointer"
              :title="notesStore.activeNote.sourceUrl"
              @click="openSourceUrl(notesStore.activeNote.sourceUrl)"
            >
              <ExternalLink class="h-3 w-3 shrink-0 text-[var(--accent)]" />
              <span class="truncate">{{ notesStore.activeNote.sourceUrl.startsWith('mynote://pdf/') ? '開啟來源 PDF 頁面' : '來源：' + notesStore.activeNote.sourceUrl }}</span>
            </button>
          </div>

          <!-- Tags Row -->
          <div class="flex flex-wrap items-center gap-1.5 text-xs">
            <span
              v-for="tag in notesStore.activeNote.tags"
              :key="tag.id"
              class="inline-flex items-center gap-1 rounded-full bg-[var(--surface-subtle)] border border-[var(--border-subtle)] px-2.5 py-0.5 text-[var(--ink-secondary)]"
            >
              <span>#{{ tag.name }}</span>
              <button
                v-if="!notesStore.activeNote.isTrashed"
                type="button"
                class="rounded-full hover:text-rose-500 cursor-pointer"
                title="移除標籤"
                @click="removeTagFromNote(tag.id)"
              >
                <X class="h-3 w-3" />
              </button>
            </span>

            <div v-if="!notesStore.activeNote.isTrashed" class="relative">
              <div class="inline-flex items-center gap-1 rounded-full px-2 py-0.5 text-[var(--ink-muted)] hover:bg-[var(--surface-subtle)] transition">
                <Plus class="h-3 w-3" />
                <input
                  v-model="newTagInput"
                  type="text"
                  placeholder="新增標籤…"
                  class="w-20 bg-transparent text-xs text-[var(--ink-primary)] placeholder:text-[var(--ink-muted)] focus:outline-none"
                  @focus="showTagDropdown = true"
                  @blur="showTagDropdown = false"
                  @keydown.enter.prevent="submitNewTag"
                />
              </div>

              <div
                v-if="showTagDropdown && availableTagsToAdd.length > 0"
                class="absolute left-0 top-full mt-1 z-20 w-44 max-h-40 overflow-y-auto rounded-xl border border-[var(--border-subtle)] bg-[var(--surface-elevated)] shadow-lg p-1"
              >
                <button
                  v-for="t in availableTagsToAdd"
                  :key="t.id"
                  type="button"
                  class="w-full text-left rounded-lg px-2.5 py-1.5 text-xs text-[var(--ink-primary)] hover:bg-[var(--surface-hover)] cursor-pointer"
                  @mousedown.prevent="selectExistingTag(t.name)"
                >
                  # {{ t.name }}
                </button>
              </div>
            </div>
          </div>
        </div>
      </div>

      <!-- In-Note Find & Replace Bar -->
      <div
        v-if="findOpen"
        class="border-y border-[var(--border-subtle)] bg-[var(--surface-list)] px-8 py-2 space-y-1.5 text-xs shrink-0"
      >
        <div class="max-w-4xl space-y-1.5">
          <div class="flex flex-wrap items-center gap-1.5">
            <button
              v-if="!notesStore.activeNote.isTrashed"
              type="button"
              class="rounded-md p-1 text-[var(--ink-muted)] hover:bg-[var(--surface-hover)] hover:text-[var(--ink-primary)] transition cursor-pointer"
              :title="replaceExpanded ? '收合取代列' : '展開取代列 (Ctrl+H)'"
              @click="replaceExpanded = !replaceExpanded"
            >
              <ChevronDown v-if="replaceExpanded" class="h-3.5 w-3.5" />
              <ChevronRight v-else class="h-3.5 w-3.5" />
            </button>

            <div class="relative flex-1 min-w-44 max-w-sm flex items-center">
              <Search class="h-3.5 w-3.5 text-[var(--ink-muted)] absolute left-2.5 pointer-events-none" />
              <input
                ref="findInputEl"
                v-model="findQuery"
                type="text"
                placeholder="在筆記中尋找…"
                class="w-full rounded-lg border border-[var(--border-subtle)] bg-[var(--surface-elevated)] pl-8 pr-3 py-1 text-xs text-[var(--ink-primary)] placeholder:text-[var(--ink-muted)] focus:outline-none focus:border-[var(--accent)]"
                @keydown.enter.exact.prevent="stepFind(1)"
                @keydown.enter.shift.prevent="stepFind(-1)"
                @keydown.escape.prevent="closeFind()"
              />
            </div>

            <span class="min-w-12 text-center text-[11px] tabular-nums text-[var(--ink-muted)]">
              {{ findTotal > 0 ? `${findActiveIndex + 1} / ${findTotal}` : findQuery ? '0 / 0' : '' }}
            </span>

            <button
              type="button"
              class="rounded-md p-1 transition cursor-pointer border"
              :class="
                findCaseSensitive
                  ? 'border-[var(--accent)] bg-[var(--accent-soft)] text-[var(--accent)]'
                  : 'border-transparent text-[var(--ink-muted)] hover:bg-[var(--surface-hover)] hover:text-[var(--ink-primary)]'
              "
              title="區分大小寫"
              @click="findCaseSensitive = !findCaseSensitive"
            >
              <CaseSensitive class="h-3.5 w-3.5" />
            </button>

            <button
              type="button"
              :disabled="findTotal === 0"
              class="rounded-md p-1 text-[var(--ink-secondary)] hover:bg-[var(--surface-hover)] disabled:opacity-35 cursor-pointer"
              title="上一個 (Shift+Enter)"
              @click="stepFind(-1)"
            >
              <ChevronUp class="h-3.5 w-3.5" />
            </button>

            <button
              type="button"
              :disabled="findTotal === 0"
              class="rounded-md p-1 text-[var(--ink-secondary)] hover:bg-[var(--surface-hover)] disabled:opacity-35 cursor-pointer"
              title="下一個 (Enter)"
              @click="stepFind(1)"
            >
              <ChevronDown class="h-3.5 w-3.5" />
            </button>

            <button
              type="button"
              class="rounded-md p-1 text-[var(--ink-muted)] hover:bg-[var(--surface-hover)] hover:text-[var(--ink-primary)] cursor-pointer"
              title="關閉尋找列 (Esc)"
              @click="closeFind()"
            >
              <X class="h-3.5 w-3.5" />
            </button>
          </div>

          <div
            v-if="replaceExpanded && !notesStore.activeNote.isTrashed"
            class="flex flex-wrap items-center gap-1.5 pl-6"
          >
            <input
              v-model="replaceText"
              type="text"
              placeholder="取代為…"
              class="flex-1 min-w-44 max-w-sm rounded-lg border border-[var(--border-subtle)] bg-[var(--surface-elevated)] px-2.5 py-1 text-xs text-[var(--ink-primary)] placeholder:text-[var(--ink-muted)] focus:outline-none focus:border-[var(--accent)]"
              @keydown.enter.exact.prevent="handleReplaceCurrent()"
              @keydown.escape.prevent="closeFind()"
            />
            <button
              type="button"
              :disabled="!findQuery || findTotal === 0"
              class="rounded-lg border border-[var(--border-subtle)] bg-[var(--surface-elevated)] hover:bg-[var(--surface-hover)] px-2.5 py-1 text-[11px] font-medium text-[var(--ink-primary)] disabled:opacity-40 cursor-pointer"
              @click="handleReplaceCurrent()"
            >
              取代
            </button>
            <button
              type="button"
              :disabled="!findQuery || findTotal === 0"
              class="rounded-lg bg-[var(--accent)] hover:bg-[var(--accent-hover)] text-white px-2.5 py-1 text-[11px] font-medium disabled:opacity-40 cursor-pointer"
              @click="handleReplaceAll()"
            >
              全部取代
            </button>
          </div>
        </div>
      </div>

      <!-- Editor Area -->
      <div class="flex-1 min-h-0 flex">
        <div class="flex-1 min-w-0 min-h-0 flex">
          <PdfReader
            v-if="selectedPdf && selectedPdf.syncStatus !== 'remote'"
            :key="`${selectedPdf.id}:${pdfStartPage}`"
            :attachment="selectedPdf"
            :initial-page="pdfStartPage"
          />
          <p v-else-if="selectedPdf" class="p-4 text-sm">PDF 原檔尚未下載，請確認同步連線。</p>
          <WysiwygEditor
            v-else-if="currentMode === 'wysiwyg'"
            ref="wysiwygRef"
            :model-value="notesStore.activeNote.contentHtml"
            :note-key="noteKey"
            :editable="!notesStore.activeNote.isTrashed"
            @update:model-value="onWysiwygChange"
            @markdown-pasted="uiStore.showToast('已自動轉換貼上的 Markdown', 'success')"
            @request-link="
              (href) =>
                emit('requestLink', href, (nextHref) => wysiwygRef?.setLink(nextHref))
            "
            @request-attachment="handlePickAttachment"
            @attach-files="handleAttachFiles"
            @preview-image="openPreviewImage"
            @image-removed="handleInlineImageRemoved"
            @search-stats="
              (total, idx) => {
                findTotal = total;
                findActiveIndex = idx;
              }
            "
          />

          <SourceEditor
            v-else-if="currentMode === 'markdown'"
            ref="sourceEditorRef"
            :model-value="sourceDraft"
            language="markdown"
            :dark="uiStore.isDark"
            :read-only="notesStore.activeNote.isTrashed"
            @update:model-value="onSourceChange"
            @attach-files="handleAttachFiles"
            @search-stats="
              (total, idx) => {
                findTotal = total;
                findActiveIndex = idx;
              }
            "
          />

          <div v-else class="flex-1 min-h-0 flex">
            <div
              class="min-w-0 h-full"
              :class="
                htmlSplitPreview
                  ? 'w-1/2 border-r border-[var(--border-subtle)]'
                  : 'w-full'
              "
            >
              <SourceEditor
                ref="sourceEditorRef"
                :model-value="sourceDraft"
                language="html"
                :dark="uiStore.isDark"
                :read-only="notesStore.activeNote.isTrashed"
                @update:model-value="onSourceChange"
                @attach-files="handleAttachFiles"
                @search-stats="
                  (total, idx) => {
                    findTotal = total;
                    findActiveIndex = idx;
                  }
                "
              />
            </div>
            <div
              v-if="htmlSplitPreview"
              ref="htmlPreviewEl"
              class="w-1/2 min-w-0 h-full overflow-y-auto px-6 py-5 tiptap-editor bg-[var(--surface-list)]"
            >
              <div class="text-[11px] font-medium text-[var(--ink-muted)] mb-3">
                HTML 即時預覽（已過濾不安全語法）
              </div>
              <div class="ProseMirror" v-html="sanitizedHtmlPreview" />
            </div>
          </div>
        </div>

        <!-- Right Outline Drawer -->
        <aside
          v-if="uiStore.outlineOpen"
          class="w-56 shrink-0 h-full border-l border-[var(--border-subtle)] bg-[var(--surface-list)] flex flex-col"
        >
          <div class="flex items-center justify-between px-3 py-2.5 border-b border-[var(--border-subtle)]">
            <div class="flex items-center gap-1.5 text-xs font-semibold text-[var(--ink-primary)]">
              <ListTree class="h-3.5 w-3.5 text-[var(--accent)]" />
              <span>大綱目錄</span>
              <span
                v-if="outlineHeadings.length > 0"
                class="text-[10px] font-normal text-[var(--ink-muted)] tabular-nums"
              >
                ({{ outlineHeadings.length }})
              </span>
            </div>
            <button
              type="button"
              class="rounded p-0.5 text-[var(--ink-muted)] hover:text-[var(--ink-primary)] cursor-pointer"
              title="關閉大綱"
              @click="uiStore.toggleOutline()"
            >
              <X class="h-3.5 w-3.5" />
            </button>
          </div>

          <div
            v-if="outlineHeadings.length === 0"
            class="flex-1 flex flex-col items-center justify-center p-4 text-center text-[11px] text-[var(--ink-muted)] space-y-1"
          >
            <p class="font-medium text-[var(--ink-secondary)]">
              這篇筆記目前沒有標題
            </p>
            <p>使用 H1–H3 標題即可自動產生目錄</p>
          </div>

          <nav v-else class="flex-1 min-h-0 overflow-y-auto p-2 space-y-0.5 text-xs">
            <button
              v-for="item in outlineHeadings"
              :key="`${item.domIndex}-${item.text}`"
              type="button"
              class="w-full text-left rounded-lg py-1.5 pr-2 text-[var(--ink-secondary)] hover:bg-[var(--surface-hover)] hover:text-[var(--ink-primary)] transition truncate cursor-pointer"
              :class="[
                item.level === 1
                  ? 'pl-2.5 font-semibold text-[var(--ink-primary)]'
                  : item.level === 2
                    ? 'pl-5'
                    : 'pl-7 text-[11px] text-[var(--ink-muted)]',
              ]"
              :title="item.text"
              @click="handleJumpToHeading(item)"
            >
              {{ item.text }}
            </button>
          </nav>
        </aside>
      </div>

      <AttachmentBar
        :attachments="visibleAttachments"
        :editable="!notesStore.activeNote.isTrashed"
        @insert-image="handleInsertAttachmentImage"
        @insert-all-images="handleInsertAllAttachmentImages"
        @preview-image="openPreviewImage"
        @preview-pdf="pdfStartPage = 1; pdfSelection = $event"
        @remove="handleRemoveAttachment"
      />
    </template>

    <!-- Empty Editor State -->
    <div
      v-else
      class="flex-1 flex flex-col items-center justify-center p-8 text-center space-y-3 text-[var(--ink-muted)]"
    >
      <p class="text-sm font-medium text-[var(--ink-secondary)]">
        選擇一篇筆記，或按下 <kbd class="rounded border border-[var(--border-subtle)] bg-[var(--surface-subtle)] px-1.5 py-0.5 text-xs font-mono">Ctrl + N</kbd> 建立新筆記
      </p>
      <p class="text-xs">
        支援一般排版、Markdown 與 HTML 三種模式無縫切換，貼上 Markdown 也會自動整理格式。
      </p>
    </div>

    <RevisionModal
      :open="revisionsOpen"
      :revisions="revisions"
      :loading="revisionsLoading"
      @close="revisionsOpen = false"
      @create-snapshot="createSnapshot"
      @restore="handleRestoreRevision"
    />

    <ImageLightbox
      :src="lightboxSrc"
      :alt="lightboxAlt"
      @close="lightboxSrc = null"
    />
  </main>
</template>
