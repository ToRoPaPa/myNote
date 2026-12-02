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
import { open as openFileDialog } from '@tauri-apps/plugin-dialog';
import { open as openExternalUrl } from '@tauri-apps/plugin-shell';
import type { AttachmentWithUrl, EditorMode, NoteRevision } from '@mynote/shared';
import {
  CaseSensitive,
  Check,
  ChevronDown,
  ChevronRight,
  ChevronUp,
  Columns2,
  Download,
  ExternalLink,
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
  RotateCcw,
  Search,
  Trash2,
  X,
} from 'lucide-vue-next';
import { useNotesStore } from '@/stores/notes';
import { useUiStore } from '@/stores/ui';
import {
  htmlToMarkdown,
  markdownToHtml,
  resolveMediaUrlsForWebview,
  sanitizeHtml,
} from '@/utils/content';
import {
  extractHeadingsFromHtml,
  findHtmlHeadingLine,
  findMarkdownHeadingLine,
  type HeadingOutlineItem,
} from '@/utils/editorTools';
import { exportNoteToFile } from '@/utils/io';
import WysiwygEditor from './WysiwygEditor.vue';
import RevisionModal from './RevisionModal.vue';
import AttachmentBar from './AttachmentBar.vue';
import ImageLightbox from './ImageLightbox.vue';

const SourceEditor = defineAsyncComponent(() => import('./SourceEditor.vue'));

const emit = defineEmits<{
  requestDeletePermanent: [id: string, title: string];
  requestLink: [initialHref: string, apply: (href: string) => void];
}>();

const notesStore = useNotesStore();
const uiStore = useUiStore();

interface SourceEditorExpose {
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

const activeNotebookLabel = computed(() => {
  const nbId = notesStore.activeNote?.notebookId;
  if (!nbId) return '未分類';
  const match = notesStore.flatNotebookOptions.find((o) => o.id === nbId);
  return match ? match.label.trim() : '未分類';
});

function handleOutsideNotebookClick(event: MouseEvent) {
  if (
    notebookMenuOpen.value &&
    notebookMenuEl.value &&
    !notebookMenuEl.value.contains(event.target as Node)
  ) {
    notebookMenuOpen.value = false;
  }
}

onMounted(() => {
  window.addEventListener('mousedown', handleOutsideNotebookClick);
});

onBeforeUnmount(() => {
  window.removeEventListener('mousedown', handleOutsideNotebookClick);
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

const saveIndicator = computed(() => {
  switch (notesStore.saveState) {
    case 'saving':
      return { text: '儲存中…', cls: 'text-amber-500' };
    case 'dirty':
      return { text: '尚未同步寫入', cls: 'text-neutral-400' };
    case 'error':
      return { text: '儲存失敗', cls: 'text-rose-500' };
    default:
      return { text: '已儲存', cls: 'text-emerald-600 dark:text-emerald-400' };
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

function onWysiwygChange(html: string) {
  notesStore.updateActiveNoteDraft({ contentHtml: html });
}

async function handleExport(format: 'markdown' | 'html') {
  if (!notesStore.activeNote) return;
  try {
    await notesStore.flushPendingSave();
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

async function handlePickAttachment() {
  if (!notesStore.activeNote || notesStore.activeNote.isTrashed) return;
  try {
    const selected = await openFileDialog({
      title: '選擇要附加的圖片或檔案',
      multiple: true,
    });
    if (!selected) return;
    const paths = Array.isArray(selected) ? selected : [selected];
    for (const p of paths) {
      const att = await notesStore.uploadAttachmentFromPath(p);
      if (att && att.mimeType.startsWith('image/') && currentMode.value === 'wysiwyg') {
        wysiwygRef.value?.insertImage(att.mediaUrl, att.filename);
      }
    }
    uiStore.showToast(`已附加 ${paths.length} 個檔案`, 'success');
  } catch (err) {
    uiStore.showToast(
      `附加失敗：${err instanceof Error ? err.message : String(err)}`,
      'error',
    );
  }
}

async function handleAttachFiles(files: File[]) {
  if (!notesStore.activeNote || notesStore.activeNote.isTrashed) return;
  try {
    for (const file of files) {
      const bytes = new Uint8Array(await file.arrayBuffer());
      const att = await notesStore.uploadAttachmentBytes(
        file.name || 'image.png',
        bytes,
        file.type || undefined,
      );
      if (att && att.mimeType.startsWith('image/') && currentMode.value === 'wysiwyg') {
        wysiwygRef.value?.insertImage(att.mediaUrl, att.filename);
      }
    }
    uiStore.showToast(`已儲存 ${files.length} 個附件至本機`, 'success');
  } catch (err) {
    uiStore.showToast(
      `附件儲存失敗：${err instanceof Error ? err.message : String(err)}`,
      'error',
    );
  }
}

function handleInsertAttachmentImage(att: AttachmentWithUrl) {
  if (currentMode.value === 'wysiwyg') {
    wysiwygRef.value?.insertImage(att.mediaUrl, att.filename);
  } else {
    uiStore.showToast('請切換至富文本模式以直接插入圖片');
  }
}

function openPreviewImage(src: string, alt: string) {
  lightboxSrc.value = src;
  lightboxAlt.value = alt;
}

async function openSourceUrl(url: string) {
  try {
    await openExternalUrl(url);
  } catch {
    window.open(url, '_blank', 'noopener,noreferrer');
  }
}
</script>

<template>
  <main class="flex-1 min-w-0 h-full flex flex-col bg-white dark:bg-neutral-950">
    <!-- Top Header Bar -->
    <header class="h-12 shrink-0 border-b border-neutral-200 dark:border-neutral-800 px-3 flex items-center justify-between gap-2">
      <div class="flex items-center gap-1.5 min-w-0">
        <button
          type="button"
          class="rounded-lg p-1.5 text-neutral-500 hover:bg-neutral-100 dark:hover:bg-neutral-800 hover:text-neutral-800 dark:hover:text-neutral-200 transition cursor-pointer"
          :title="uiStore.sidebarCollapsed ? '展開側邊欄' : '收合側邊欄'"
          @click="uiStore.toggleSidebar()"
        >
          <PanelLeft class="h-4 w-4" />
        </button>

        <button
          type="button"
          class="rounded-lg p-1.5 text-neutral-500 hover:bg-neutral-100 dark:hover:bg-neutral-800 hover:text-neutral-800 dark:hover:text-neutral-200 transition cursor-pointer"
          :title="uiStore.focusMode ? '退出專注模式 (Ctrl+\\)' : '專注模式 (Ctrl+\\)'"
          @click="uiStore.toggleFocusMode()"
        >
          <Minimize2 v-if="uiStore.focusMode" class="h-4 w-4 text-indigo-500" />
          <Maximize2 v-else class="h-4 w-4" />
        </button>

        <!-- Notebook Selector -->
        <div
          v-if="notesStore.activeNote"
          ref="notebookMenuEl"
          class="relative ml-1"
        >
          <button
            type="button"
            class="inline-flex items-center gap-1.5 max-w-52 rounded-lg border border-neutral-200 dark:border-neutral-800 bg-neutral-50 dark:bg-neutral-900 hover:bg-neutral-100 dark:hover:bg-neutral-800 px-2.5 py-1 text-xs text-neutral-800 dark:text-neutral-100 transition cursor-pointer"
            title="所屬筆記本"
            @click="notebookMenuOpen = !notebookMenuOpen"
          >
            <Folder
              v-if="notesStore.activeNote.notebookId"
              class="h-3.5 w-3.5 shrink-0 text-indigo-500"
            />
            <Inbox v-else class="h-3.5 w-3.5 shrink-0 text-neutral-400" />
            <span class="truncate">{{ activeNotebookLabel }}</span>
            <ChevronDown class="h-3 w-3 shrink-0 text-neutral-400" />
          </button>

          <div
            v-if="notebookMenuOpen"
            class="absolute left-0 top-full mt-1 z-30 w-56 max-h-64 overflow-y-auto rounded-xl border border-neutral-200 dark:border-neutral-800 bg-white dark:bg-neutral-900 shadow-xl p-1 text-xs space-y-0.5"
          >
            <button
              type="button"
              class="w-full flex items-center justify-between gap-2 rounded-lg px-2.5 py-1.5 text-left text-neutral-800 dark:text-neutral-100 hover:bg-neutral-100 dark:hover:bg-neutral-800 cursor-pointer"
              @click="
                notesStore.moveActiveNoteToNotebook(null);
                notebookMenuOpen = false;
              "
            >
              <span class="flex items-center gap-1.5 truncate">
                <Inbox class="h-3.5 w-3.5 shrink-0 text-neutral-400" />
                <span>未分類</span>
              </span>
              <Check
                v-if="!notesStore.activeNote.notebookId"
                class="h-3.5 w-3.5 shrink-0 text-indigo-600 dark:text-indigo-400"
              />
            </button>

            <button
              v-for="opt in notesStore.flatNotebookOptions"
              :key="opt.id"
              type="button"
              class="w-full flex items-center justify-between gap-2 rounded-lg px-2.5 py-1.5 text-left text-neutral-800 dark:text-neutral-100 hover:bg-neutral-100 dark:hover:bg-neutral-800 cursor-pointer"
              @click="
                notesStore.moveActiveNoteToNotebook(opt.id);
                notebookMenuOpen = false;
              "
            >
              <span class="truncate">{{ opt.label }}</span>
              <Check
                v-if="notesStore.activeNote.notebookId === opt.id"
                class="h-3.5 w-3.5 shrink-0 text-indigo-600 dark:text-indigo-400"
              />
            </button>
          </div>
        </div>
      </div>

      <!-- Tri-Mode Switcher -->
      <div
        v-if="notesStore.activeNote"
        class="inline-flex items-center rounded-xl bg-neutral-100 dark:bg-neutral-900 p-0.5 border border-neutral-200/70 dark:border-neutral-800 text-xs"
      >
        <button
          type="button"
          class="rounded-lg px-2.5 py-1 font-medium transition cursor-pointer"
          :class="
            currentMode === 'wysiwyg'
              ? 'bg-white dark:bg-neutral-800 text-indigo-600 dark:text-indigo-400 shadow-2xs'
              : 'text-neutral-500 hover:text-neutral-800 dark:hover:text-neutral-200'
          "
          @click="switchMode('wysiwyg')"
        >
          富文本
        </button>
        <button
          type="button"
          class="rounded-lg px-2.5 py-1 font-medium transition cursor-pointer"
          :class="
            currentMode === 'markdown'
              ? 'bg-white dark:bg-neutral-800 text-indigo-600 dark:text-indigo-400 shadow-2xs'
              : 'text-neutral-500 hover:text-neutral-800 dark:hover:text-neutral-200'
          "
          @click="switchMode('markdown')"
        >
          Markdown
        </button>
        <button
          type="button"
          class="rounded-lg px-2.5 py-1 font-medium transition cursor-pointer"
          :class="
            currentMode === 'html'
              ? 'bg-white dark:bg-neutral-800 text-indigo-600 dark:text-indigo-400 shadow-2xs'
              : 'text-neutral-500 hover:text-neutral-800 dark:hover:text-neutral-200'
          "
          @click="switchMode('html')"
        >
          HTML
        </button>
      </div>

      <!-- Right Actions & Save State -->
      <div v-if="notesStore.activeNote" class="flex items-center gap-1">
        <span class="mr-2 hidden sm:inline-flex items-center gap-1 text-[11px]" :class="saveIndicator.cls">
          <Check v-if="notesStore.saveState === 'saved'" class="h-3 w-3" />
          {{ saveIndicator.text }}
        </span>

        <button
          type="button"
          class="rounded-lg p-1.5 transition cursor-pointer"
          :class="
            findOpen
              ? 'bg-indigo-50 dark:bg-indigo-950/60 text-indigo-600 dark:text-indigo-400'
              : 'text-neutral-500 hover:bg-neutral-100 dark:hover:bg-neutral-800'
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
              ? 'bg-indigo-50 dark:bg-indigo-950/60 text-indigo-600 dark:text-indigo-400'
              : 'text-neutral-500 hover:bg-neutral-100 dark:hover:bg-neutral-800'
          "
          title="切換右側大綱目錄"
          @click="uiStore.toggleOutline()"
        >
          <ListTree class="h-4 w-4" />
        </button>

        <button
          v-if="currentMode === 'html'"
          type="button"
          class="rounded-lg p-1.5 transition cursor-pointer"
          :class="
            htmlSplitPreview
              ? 'bg-indigo-50 dark:bg-indigo-950/60 text-indigo-600 dark:text-indigo-400'
              : 'text-neutral-500 hover:bg-neutral-100 dark:hover:bg-neutral-800'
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
            notesStore.activeNote.isPinned
              ? 'text-amber-500 bg-amber-50 dark:bg-amber-950/40'
              : 'text-neutral-500 hover:bg-neutral-100 dark:hover:bg-neutral-800'
          "
          :title="notesStore.activeNote.isPinned ? '取消釘選' : '釘選筆記'"
          @click="notesStore.togglePinActiveNote()"
        >
          <PinOff v-if="notesStore.activeNote.isPinned" class="h-4 w-4" />
          <Pin v-else class="h-4 w-4" />
        </button>

        <button
          type="button"
          class="rounded-lg p-1.5 text-neutral-500 hover:bg-neutral-100 dark:hover:bg-neutral-800 transition cursor-pointer"
          title="版本歷史快照"
          @click="openRevisions"
        >
          <History class="h-4 w-4" />
        </button>

        <button
          type="button"
          class="rounded-lg px-2 py-1 text-xs text-neutral-600 dark:text-neutral-300 hover:bg-neutral-100 dark:hover:bg-neutral-800 inline-flex items-center gap-1 transition cursor-pointer"
          title="匯出為 Markdown"
          @click="handleExport('markdown')"
        >
          <Download class="h-3.5 w-3.5" />
          <span class="hidden md:inline">MD</span>
        </button>

        <button
          type="button"
          class="rounded-lg px-2 py-1 text-xs text-neutral-600 dark:text-neutral-300 hover:bg-neutral-100 dark:hover:bg-neutral-800 inline-flex items-center gap-1 transition cursor-pointer"
          title="匯出為 HTML"
          @click="handleExport('html')"
        >
          <Download class="h-3.5 w-3.5" />
          <span class="hidden md:inline">HTML</span>
        </button>

        <button
          v-if="!notesStore.activeNote.isTrashed"
          type="button"
          class="rounded-lg p-1.5 text-neutral-500 hover:bg-rose-50 dark:hover:bg-rose-950/40 hover:text-rose-600 transition cursor-pointer"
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
        class="bg-rose-50 dark:bg-rose-950/40 border-b border-rose-200 dark:border-rose-900 px-6 py-2 flex items-center justify-between text-xs text-rose-700 dark:text-rose-200"
      >
        <span>此筆記目前位於垃圾桶中，還原後即可繼續編輯與整理。</span>
        <div class="flex items-center gap-2">
          <button
            type="button"
            class="inline-flex items-center gap-1 rounded-lg bg-white dark:bg-neutral-900 border border-rose-200 dark:border-rose-800 px-2.5 py-1 font-medium text-neutral-800 dark:text-neutral-100 hover:bg-neutral-50 cursor-pointer"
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
            class="inline-flex items-center gap-1 rounded-lg bg-rose-600 px-2.5 py-1 font-medium text-white hover:bg-rose-700 cursor-pointer"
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

      <!-- Title & Tags Header -->
      <div class="px-10 pt-5 pb-3 border-b border-neutral-100 dark:border-neutral-900">
        <div class="max-w-4xl space-y-2.5">
          <input
            :value="notesStore.activeNote.title"
            :disabled="notesStore.activeNote.isTrashed"
            type="text"
            placeholder="未命名筆記"
            class="w-full bg-transparent text-2xl font-bold tracking-tight text-neutral-900 dark:text-neutral-100 placeholder:text-neutral-300 dark:placeholder:text-neutral-700 focus:outline-none"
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
              class="inline-flex items-center gap-1.5 max-w-full rounded-lg bg-neutral-100 dark:bg-neutral-900 hover:bg-neutral-200/70 dark:hover:bg-neutral-800 px-2.5 py-1 text-[11px] text-neutral-600 dark:text-neutral-400 transition cursor-pointer"
              :title="notesStore.activeNote.sourceUrl"
              @click="openSourceUrl(notesStore.activeNote.sourceUrl)"
            >
              <ExternalLink class="h-3 w-3 shrink-0 text-indigo-500" />
              <span class="truncate">來源：{{ notesStore.activeNote.sourceUrl }}</span>
            </button>
          </div>

          <!-- Tags Row -->
          <div class="flex flex-wrap items-center gap-1.5 text-xs">
            <span
              v-for="tag in notesStore.activeNote.tags"
              :key="tag.id"
              class="inline-flex items-center gap-1 rounded-full bg-indigo-50 dark:bg-indigo-950/60 border border-indigo-200/70 dark:border-indigo-900 px-2.5 py-0.5 text-indigo-700 dark:text-indigo-300"
            >
              <span>#{{ tag.name }}</span>
              <button
                v-if="!notesStore.activeNote.isTrashed"
                type="button"
                class="rounded-full hover:text-rose-600"
                title="移除標籤"
                @click="removeTagFromNote(tag.id)"
              >
                <X class="h-3 w-3" />
              </button>
            </span>

            <div v-if="!notesStore.activeNote.isTrashed" class="relative">
              <div class="inline-flex items-center gap-1 rounded-full border border-dashed border-neutral-300 dark:border-neutral-700 px-2.5 py-0.5 text-neutral-500">
                <Plus class="h-3 w-3" />
                <input
                  v-model="newTagInput"
                  type="text"
                  placeholder="新增標籤…"
                  class="w-24 bg-transparent text-xs text-neutral-700 dark:text-neutral-200 placeholder:text-neutral-400 focus:outline-none"
                  @focus="showTagDropdown = true"
                  @blur="showTagDropdown = false"
                  @keydown.enter.prevent="submitNewTag"
                />
              </div>

              <div
                v-if="showTagDropdown && availableTagsToAdd.length > 0"
                class="absolute left-0 top-full mt-1 z-20 w-44 max-h-40 overflow-y-auto rounded-xl border border-neutral-200 dark:border-neutral-800 bg-white dark:bg-neutral-900 shadow-lg p-1"
              >
                <button
                  v-for="t in availableTagsToAdd"
                  :key="t.id"
                  type="button"
                  class="w-full text-left rounded-lg px-2.5 py-1.5 text-xs text-neutral-700 dark:text-neutral-200 hover:bg-indigo-50 dark:hover:bg-indigo-950/50"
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
        class="border-b border-neutral-200 dark:border-neutral-800 bg-neutral-50/90 dark:bg-neutral-900/80 px-4 py-2 space-y-1.5 text-xs shrink-0"
      >
        <div class="flex flex-wrap items-center gap-1.5">
          <button
            v-if="!notesStore.activeNote.isTrashed"
            type="button"
            class="rounded-md p-1 text-neutral-500 hover:bg-neutral-200/70 dark:hover:bg-neutral-800 transition cursor-pointer"
            :title="replaceExpanded ? '收合取代列' : '展開取代列 (Ctrl+H)'"
            @click="replaceExpanded = !replaceExpanded"
          >
            <ChevronDown v-if="replaceExpanded" class="h-3.5 w-3.5" />
            <ChevronRight v-else class="h-3.5 w-3.5" />
          </button>

          <div class="relative flex-1 min-w-44 max-w-sm flex items-center">
            <Search class="h-3.5 w-3.5 text-neutral-400 absolute left-2.5 pointer-events-none" />
            <input
              ref="findInputEl"
              v-model="findQuery"
              type="text"
              placeholder="在筆記中尋找…"
              class="w-full rounded-lg border border-neutral-300 dark:border-neutral-700 bg-white dark:bg-neutral-950 pl-8 pr-3 py-1 text-xs focus:outline-none focus:ring-2 focus:ring-indigo-500"
              @keydown.enter.exact.prevent="stepFind(1)"
              @keydown.enter.shift.prevent="stepFind(-1)"
              @keydown.escape.prevent="closeFind()"
            />
          </div>

          <span class="min-w-12 text-center text-[11px] tabular-nums text-neutral-500 dark:text-neutral-400">
            {{ findTotal > 0 ? `${findActiveIndex + 1} / ${findTotal}` : findQuery ? '0 / 0' : '' }}
          </span>

          <button
            type="button"
            class="rounded-md p-1 transition cursor-pointer border"
            :class="
              findCaseSensitive
                ? 'border-indigo-500 bg-indigo-50 dark:bg-indigo-950/60 text-indigo-600 dark:text-indigo-300'
                : 'border-transparent text-neutral-500 hover:bg-neutral-200/70 dark:hover:bg-neutral-800'
            "
            title="區分大小寫"
            @click="findCaseSensitive = !findCaseSensitive"
          >
            <CaseSensitive class="h-3.5 w-3.5" />
          </button>

          <button
            type="button"
            :disabled="findTotal === 0"
            class="rounded-md p-1 text-neutral-600 dark:text-neutral-300 hover:bg-neutral-200/70 dark:hover:bg-neutral-800 disabled:opacity-35 cursor-pointer"
            title="上一個 (Shift+Enter)"
            @click="stepFind(-1)"
          >
            <ChevronUp class="h-3.5 w-3.5" />
          </button>

          <button
            type="button"
            :disabled="findTotal === 0"
            class="rounded-md p-1 text-neutral-600 dark:text-neutral-300 hover:bg-neutral-200/70 dark:hover:bg-neutral-800 disabled:opacity-35 cursor-pointer"
            title="下一個 (Enter)"
            @click="stepFind(1)"
          >
            <ChevronDown class="h-3.5 w-3.5" />
          </button>

          <button
            type="button"
            class="rounded-md p-1 text-neutral-500 hover:bg-neutral-200/70 dark:hover:bg-neutral-800 hover:text-neutral-800 dark:hover:text-neutral-200 cursor-pointer"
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
            class="flex-1 min-w-44 max-w-sm rounded-lg border border-neutral-300 dark:border-neutral-700 bg-white dark:bg-neutral-950 px-2.5 py-1 text-xs focus:outline-none focus:ring-2 focus:ring-indigo-500"
            @keydown.enter.exact.prevent="handleReplaceCurrent()"
            @keydown.escape.prevent="closeFind()"
          />
          <button
            type="button"
            :disabled="!findQuery || findTotal === 0"
            class="rounded-lg border border-neutral-300 dark:border-neutral-700 bg-white dark:bg-neutral-900 hover:bg-neutral-100 dark:hover:bg-neutral-800 px-2.5 py-1 text-[11px] font-medium disabled:opacity-40 cursor-pointer"
            @click="handleReplaceCurrent()"
          >
            取代
          </button>
          <button
            type="button"
            :disabled="!findQuery || findTotal === 0"
            class="rounded-lg bg-indigo-600 hover:bg-indigo-700 text-white px-2.5 py-1 text-[11px] font-medium disabled:opacity-40 cursor-pointer"
            @click="handleReplaceAll()"
          >
            全部取代
          </button>
        </div>
      </div>

      <!-- Editor Area -->
      <div class="flex-1 min-h-0 flex">
        <div class="flex-1 min-w-0 min-h-0 flex">
          <WysiwygEditor
            v-if="currentMode === 'wysiwyg'"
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
                  ? 'w-1/2 border-r border-neutral-200 dark:border-neutral-800'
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
              class="w-1/2 min-w-0 h-full overflow-y-auto px-6 py-5 tiptap-editor bg-neutral-50/40 dark:bg-neutral-900/30"
            >
              <div class="text-[11px] font-medium text-neutral-400 mb-3">
                HTML 即時預覽（已過濾不安全語法）
              </div>
              <div class="ProseMirror" v-html="sanitizedHtmlPreview" />
            </div>
          </div>
        </div>

        <!-- Right Outline Drawer -->
        <aside
          v-if="uiStore.outlineOpen"
          class="w-56 shrink-0 h-full border-l border-neutral-200 dark:border-neutral-800 bg-neutral-50/50 dark:bg-neutral-900/30 flex flex-col"
        >
          <div class="flex items-center justify-between px-3 py-2.5 border-b border-neutral-200/70 dark:border-neutral-800">
            <div class="flex items-center gap-1.5 text-xs font-semibold text-neutral-700 dark:text-neutral-200">
              <ListTree class="h-3.5 w-3.5 text-indigo-500" />
              <span>大綱目錄</span>
              <span
                v-if="outlineHeadings.length > 0"
                class="text-[10px] font-normal text-neutral-400 tabular-nums"
              >
                ({{ outlineHeadings.length }})
              </span>
            </div>
            <button
              type="button"
              class="rounded p-0.5 text-neutral-400 hover:text-neutral-700 dark:hover:text-neutral-200 cursor-pointer"
              title="關閉大綱"
              @click="uiStore.toggleOutline()"
            >
              <X class="h-3.5 w-3.5" />
            </button>
          </div>

          <div
            v-if="outlineHeadings.length === 0"
            class="flex-1 flex flex-col items-center justify-center p-4 text-center text-[11px] text-neutral-400 space-y-1"
          >
            <p class="font-medium text-neutral-500 dark:text-neutral-400">
              這篇筆記目前沒有標題
            </p>
            <p>使用 H1–H3 標題即可自動產生目錄</p>
          </div>

          <nav v-else class="flex-1 min-h-0 overflow-y-auto p-2 space-y-0.5 text-xs">
            <button
              v-for="item in outlineHeadings"
              :key="`${item.domIndex}-${item.text}`"
              type="button"
              class="w-full text-left rounded-lg py-1.5 pr-2 text-neutral-600 dark:text-neutral-300 hover:bg-indigo-50 dark:hover:bg-indigo-950/50 hover:text-indigo-700 dark:hover:text-indigo-300 transition truncate cursor-pointer"
              :class="[
                item.level === 1
                  ? 'pl-2.5 font-semibold text-neutral-800 dark:text-neutral-100'
                  : item.level === 2
                    ? 'pl-5'
                    : 'pl-7 text-[11px] text-neutral-500 dark:text-neutral-400',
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
        :attachments="notesStore.activeAttachments"
        :editable="!notesStore.activeNote.isTrashed"
        @insert-image="handleInsertAttachmentImage"
        @preview-image="openPreviewImage"
        @remove="
          (id) =>
            notesStore
              .removeAttachment(id)
              .then(() => uiStore.showToast('已移除附件'))
        "
      />
    </template>

    <!-- Empty Editor State -->
    <div
      v-else
      class="flex-1 flex flex-col items-center justify-center p-8 text-center space-y-3 text-neutral-400"
    >
      <p class="text-sm font-medium text-neutral-500 dark:text-neutral-400">
        選擇一篇筆記，或按下 <kbd class="rounded border border-neutral-300 dark:border-neutral-700 px-1.5 py-0.5 text-xs font-mono">Ctrl + N</kbd> 建立新筆記
      </p>
      <p class="text-xs">
        支援富文本、Markdown 原始碼、HTML 原始碼三模式無縫切換，以及貼上 Markdown 自動排版。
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
