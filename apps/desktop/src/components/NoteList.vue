<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref, watch } from 'vue';
import {
  ArrowDownWideNarrow,
  ArrowUpNarrowWide,
  Check,
  CheckSquare,
  ChevronDown,
  FolderInput,
  GitMerge,
  Inbox,
  Pin,
  RotateCcw,
  Search,
  Sparkles,
  Tag,
  Trash2,
  X,
} from 'lucide-vue-next';
import type { NoteListItem, SearchHit } from '@mynote/shared';
import { useNotesStore } from '@/stores/notes';
import { useUiStore, type NoteSortField } from '@/stores/ui';
import { formatRelativeTimeZh, sanitizeSnippet } from '@/utils/content';
import type { AiShareScope } from '@/utils/aiExport';
import MergeNotesModal from './MergeNotesModal.vue';

const emit = defineEmits<{
  requestBatchDeletePermanent: [ids: string[], onDone: () => void];
  requestShareAi: [scope: AiShareScope];
}>();

const ITEM_HEIGHT = 88;
const OVERSCAN = 6;

const SORT_OPTIONS: { field: NoteSortField; label: string }[] = [
  { field: 'updatedAt', label: '更新時間' },
  { field: 'createdAt', label: '建立時間' },
  { field: 'title', label: '標題名稱' },
];

const notesStore = useNotesStore();
const uiStore = useUiStore();

const searchInputEl = ref<HTMLInputElement | null>(null);
const scrollContainerEl = ref<HTMLDivElement | null>(null);
const sortMenuEl = ref<HTMLDivElement | null>(null);
const sortMenuOpen = ref(false);
const batchMoveMenuEl = ref<HTMLDivElement | null>(null);
const batchTagMenuEl = ref<HTMLDivElement | null>(null);
const scrollTop = ref(0);
const viewportHeight = ref(600);

const multiSelectMode = ref(false);
const selectedIds = ref<Set<string>>(new Set());
const lastAnchorId = ref<string | null>(null);
const batchBusy = ref(false);
const batchMoveMenuOpen = ref(false);
const batchTagMenuOpen = ref(false);
const batchTagInput = ref('');
const mergeNotes = ref<{ id: string; title: string }[] | null>(null);
const mergeError = ref<string | null>(null);

const isSearchActive = computed(() => notesStore.searchQuery.trim().length > 0);

const activeSortLabel = computed(
  () =>
    SORT_OPTIONS.find((o) => o.field === uiStore.noteSortField)?.label ??
    '更新時間',
);

type RowEntry =
  | { kind: 'note'; id: string; data: NoteListItem }
  | { kind: 'hit'; id: string; data: SearchHit };

const rows = computed<RowEntry[]>(() => {
  if (isSearchActive.value) {
    return notesStore.searchHits.map((hit) => ({
      kind: 'hit',
      id: hit.noteId,
      data: hit,
    }));
  }

  const field = uiStore.noteSortField;
  const factor = uiStore.noteSortDirection === 'asc' ? 1 : -1;
  const sorted = [...notesStore.notes].sort((a, b) => {
    if (a.isPinned !== b.isPinned) {
      return a.isPinned ? -1 : 1;
    }
    let cmp = 0;
    if (field === 'updatedAt') {
      cmp = a.updatedAt.localeCompare(b.updatedAt);
    } else if (field === 'createdAt') {
      cmp = a.createdAt.localeCompare(b.createdAt);
    } else {
      cmp = (a.title || '未命名筆記').localeCompare(
        b.title || '未命名筆記',
        'zh-Hant',
        { numeric: true, sensitivity: 'base' },
      );
    }
    if (cmp !== 0) return cmp * factor;
    return b.updatedAt.localeCompare(a.updatedAt);
  });

  return sorted.map((n) => ({
    kind: 'note',
    id: n.id,
    data: n,
  }));
});

const totalHeight = computed(() => rows.value.length * ITEM_HEIGHT);
const selectedCount = computed(() => selectedIds.value.size);
const allSelected = computed(
  () => rows.value.length > 0 && selectedIds.value.size === rows.value.length,
);

const filteredBatchTags = computed(() => {
  const q = batchTagInput.value.trim().toLowerCase();
  if (!q) return notesStore.tags;
  return notesStore.tags.filter((t) => t.name.toLowerCase().includes(q));
});

const visibleWindow = computed(() => {
  const start = Math.max(0, Math.floor(scrollTop.value / ITEM_HEIGHT) - OVERSCAN);
  const count = Math.ceil(viewportHeight.value / ITEM_HEIGHT) + OVERSCAN * 2;
  const end = Math.min(rows.value.length, start + count);
  return {
    start,
    items: rows.value.slice(start, end),
  };
});

function handleScroll() {
  if (!scrollContainerEl.value) return;
  scrollTop.value = scrollContainerEl.value.scrollTop;
}

let resizeObserver: ResizeObserver | null = null;

function handleOutsideClick(event: MouseEvent) {
  const target = event.target as Node;
  if (sortMenuOpen.value && sortMenuEl.value && !sortMenuEl.value.contains(target)) {
    sortMenuOpen.value = false;
  }
  if (
    batchMoveMenuOpen.value &&
    batchMoveMenuEl.value &&
    !batchMoveMenuEl.value.contains(target)
  ) {
    batchMoveMenuOpen.value = false;
  }
  if (
    batchTagMenuOpen.value &&
    batchTagMenuEl.value &&
    !batchTagMenuEl.value.contains(target)
  ) {
    batchTagMenuOpen.value = false;
  }
}

function handleWindowKeydown(event: KeyboardEvent) {
  if (event.key !== 'Escape' || !multiSelectMode.value) return;
  if (batchMoveMenuOpen.value || batchTagMenuOpen.value) {
    batchMoveMenuOpen.value = false;
    batchTagMenuOpen.value = false;
    return;
  }
  const activeEl = document.activeElement as HTMLElement | null;
  if (activeEl?.closest('.ProseMirror, .cm-editor, input, textarea')) {
    return;
  }
  exitMultiSelect();
}

onMounted(() => {
  window.addEventListener('mousedown', handleOutsideClick);
  window.addEventListener('keydown', handleWindowKeydown);
  if (scrollContainerEl.value) {
    viewportHeight.value = scrollContainerEl.value.clientHeight || 600;
    resizeObserver = new ResizeObserver((entries) => {
      for (const entry of entries) {
        viewportHeight.value = entry.contentRect.height || 600;
      }
    });
    resizeObserver.observe(scrollContainerEl.value);
  }
});

onUnmounted(() => {
  window.removeEventListener('mousedown', handleOutsideClick);
  window.removeEventListener('keydown', handleWindowKeydown);
  resizeObserver?.disconnect();
});

watch(
  () => [
    notesStore.activeView,
    isSearchActive.value,
    uiStore.noteSortField,
    uiStore.noteSortDirection,
  ],
  () => {
    if (scrollContainerEl.value) {
      scrollContainerEl.value.scrollTop = 0;
      scrollTop.value = 0;
    }
  },
);

watch(
  () => notesStore.activeView,
  () => {
    exitMultiSelect();
  },
);

watch(rows, (nextRows) => {
  if (selectedIds.value.size === 0) return;
  const valid = new Set(nextRows.map((r) => r.id));
  const pruned = new Set<string>();
  for (const id of selectedIds.value) {
    if (valid.has(id)) pruned.add(id);
  }
  if (pruned.size !== selectedIds.value.size) {
    selectedIds.value = pruned;
  }
});

function toggleMultiSelectMode() {
  if (multiSelectMode.value) {
    exitMultiSelect();
    return;
  }
  multiSelectMode.value = true;
  batchMoveMenuOpen.value = false;
  batchTagMenuOpen.value = false;
  if (
    notesStore.activeNote &&
    rows.value.some((r) => r.id === notesStore.activeNote?.id)
  ) {
    selectedIds.value = new Set([notesStore.activeNote.id]);
    lastAnchorId.value = notesStore.activeNote.id;
  } else {
    selectedIds.value = new Set();
    lastAnchorId.value = null;
  }
}

function exitMultiSelect() {
  multiSelectMode.value = false;
  selectedIds.value = new Set();
  lastAnchorId.value = null;
  batchMoveMenuOpen.value = false;
  batchTagMenuOpen.value = false;
  batchTagInput.value = '';
}

function toggleSelectAll() {
  if (allSelected.value) {
    selectedIds.value = new Set();
  } else {
    selectedIds.value = new Set(rows.value.map((r) => r.id));
  }
}

function toggleSelectionId(id: string) {
  const next = new Set(selectedIds.value);
  if (next.has(id)) {
    next.delete(id);
  } else {
    next.add(id);
  }
  selectedIds.value = next;
  lastAnchorId.value = id;
}

function handleRowClick(entry: RowEntry, event: MouseEvent) {
  if (event.shiftKey && rows.value.length > 0) {
    const anchor =
      lastAnchorId.value ?? notesStore.activeNote?.id ?? entry.id;
    const anchorIdx = rows.value.findIndex((r) => r.id === anchor);
    const targetIdx = rows.value.findIndex((r) => r.id === entry.id);
    if (anchorIdx !== -1 && targetIdx !== -1) {
      const start = Math.min(anchorIdx, targetIdx);
      const end = Math.max(anchorIdx, targetIdx);
      const next = new Set(selectedIds.value);
      for (let i = start; i <= end; i += 1) {
        next.add(rows.value[i].id);
      }
      multiSelectMode.value = true;
      selectedIds.value = next;
      return;
    }
  }

  if (event.ctrlKey || event.metaKey) {
    if (!multiSelectMode.value) {
      const next = new Set<string>();
      if (
        notesStore.activeNote &&
        notesStore.activeNote.id !== entry.id &&
        rows.value.some((r) => r.id === notesStore.activeNote?.id)
      ) {
        next.add(notesStore.activeNote.id);
      }
      next.add(entry.id);
      multiSelectMode.value = true;
      selectedIds.value = next;
      lastAnchorId.value = entry.id;
      return;
    }
    toggleSelectionId(entry.id);
    return;
  }

  if (multiSelectMode.value) {
    toggleSelectionId(entry.id);
    return;
  }

  lastAnchorId.value = entry.id;
  void notesStore.selectNote(entry.id).catch((err) => {
    uiStore.showToast(`切換筆記失敗：${String(err)}`, 'error');
  });
}

async function handleBatchMove(notebookId: string | null, label: string) {
  const ids = Array.from(selectedIds.value);
  if (ids.length === 0 || batchBusy.value) return;
  batchBusy.value = true;
  batchMoveMenuOpen.value = false;
  try {
    const count = await notesStore.batchMoveNotesToNotebook(ids, notebookId);
    uiStore.showToast(`已將 ${count} 篇筆記移至「${label}」`, 'success');
    exitMultiSelect();
  } catch (err) {
    uiStore.showToast(
      `批次移動失敗：${err instanceof Error ? err.message : String(err)}`,
      'error',
    );
  } finally {
    batchBusy.value = false;
  }
}

async function handleBatchAddTag(rawName: string) {
  const ids = Array.from(selectedIds.value);
  const name = rawName.trim().replace(/^#/, '');
  if (ids.length === 0 || !name || batchBusy.value) return;
  batchBusy.value = true;
  batchTagMenuOpen.value = false;
  try {
    const res = await notesStore.batchAddTagToNotes(ids, name);
    batchTagInput.value = '';
    uiStore.showToast(`已為 ${res.count} 篇筆記加上標籤 #${res.tagName}`, 'success');
  } catch (err) {
    uiStore.showToast(
      `批次加標籤失敗：${err instanceof Error ? err.message : String(err)}`,
      'error',
    );
  } finally {
    batchBusy.value = false;
  }
}

function openMergeNotes() {
  const selected = rows.value
    .filter((entry) => selectedIds.value.has(entry.id))
    .map((entry) => ({ id: entry.id, title: entry.data.title || '未命名筆記' }));
  if (selected.length < 2 || batchBusy.value) return;
  mergeError.value = null;
  mergeNotes.value = selected;
}

function openShareCurrentListForAi() {
  if (notesStore.isTrashView || rows.value.length === 0) return;
  if (isSearchActive.value) {
    emit('requestShareAi', {
      kind: 'selection',
      noteIds: rows.value.map((r) => r.id),
      label: `搜尋「${notesStore.searchQuery.trim()}」`,
    });
    return;
  }
  if (notesStore.activeView.kind === 'notebook') {
    emit('requestShareAi', {
      kind: 'notebook',
      notebookId: notesStore.activeView.id,
      name: notesStore.activeViewTitle,
    });
    return;
  }
  if (notesStore.activeView.kind === 'tag') {
    emit('requestShareAi', {
      kind: 'tag',
      tagId: notesStore.activeView.id,
      name: notesStore.activeViewTitle.replace(/^#/, ''),
    });
    return;
  }
  emit('requestShareAi', {
    kind: 'selection',
    noteIds: rows.value.map((r) => r.id),
    label: notesStore.activeViewTitle,
  });
}

function openShareSelectedForAi() {
  const orderedSelectedIds = rows.value
    .filter((entry) => selectedIds.value.has(entry.id))
    .map((entry) => entry.id);
  if (orderedSelectedIds.length === 0 || batchBusy.value) return;
  emit('requestShareAi', {
    kind: 'selection',
    noteIds: orderedSelectedIds,
    label: `已選 ${orderedSelectedIds.length} 篇筆記`,
  });
}

async function handleMergeNotes(ids: string[], keepOriginals: boolean) {
  if (batchBusy.value) return;
  batchBusy.value = true;
  mergeError.value = null;
  try {
    await notesStore.batchMergeNotes(ids, keepOriginals);
    mergeNotes.value = null;
    exitMultiSelect();
    uiStore.showToast(
      keepOriginals
        ? `已合併 ${ids.length} 篇筆記`
        : `已合併 ${ids.length} 篇筆記，原筆記已移到垃圾桶`,
      'success',
    );
  } catch (err) {
    mergeError.value = err instanceof Error ? err.message : String(err);
  } finally {
    batchBusy.value = false;
  }
}

async function handleTrashNote(id: string) {
  if (batchBusy.value) return;
  batchBusy.value = true;
  try {
    await notesStore.batchTrashNotes([id]);
    uiStore.showToast('已移至垃圾桶');
  } catch (err) {
    uiStore.showToast(
      `移至垃圾桶失敗：${err instanceof Error ? err.message : String(err)}`,
      'error',
    );
  } finally {
    batchBusy.value = false;
  }
}

async function handleBatchTrash() {
  const ids = Array.from(selectedIds.value);
  if (ids.length === 0 || batchBusy.value) return;
  batchBusy.value = true;
  try {
    const count = await notesStore.batchTrashNotes(ids);
    uiStore.showToast(`已將 ${count} 篇筆記移至垃圾桶`);
    exitMultiSelect();
  } catch (err) {
    uiStore.showToast(
      `批次移除失敗：${err instanceof Error ? err.message : String(err)}`,
      'error',
    );
  } finally {
    batchBusy.value = false;
  }
}

async function handleBatchRestore() {
  const ids = Array.from(selectedIds.value);
  if (ids.length === 0 || batchBusy.value) return;
  batchBusy.value = true;
  try {
    const count = await notesStore.batchRestoreNotes(ids);
    uiStore.showToast(`已從垃圾桶還原 ${count} 篇筆記`, 'success');
    exitMultiSelect();
  } catch (err) {
    uiStore.showToast(
      `批次還原失敗：${err instanceof Error ? err.message : String(err)}`,
      'error',
    );
  } finally {
    batchBusy.value = false;
  }
}

function requestBatchDeletePermanent() {
  const ids = Array.from(selectedIds.value);
  if (ids.length === 0 || batchBusy.value) return;
  emit('requestBatchDeletePermanent', ids, exitMultiSelect);
}

function focusSearch() {
  searchInputEl.value?.focus();
  searchInputEl.value?.select();
}

defineExpose({ focusSearch });
</script>

<template>
  <section class="w-[280px] shrink-0 h-full flex flex-col border-r border-[var(--border-subtle)] bg-[var(--surface-list)]">
    <!-- Search & Header -->
    <div class="p-3 space-y-2 border-b border-[var(--border-subtle)]">
      <div class="relative flex items-center">
        <Search class="h-3.5 w-3.5 text-[var(--ink-muted)] absolute left-3 pointer-events-none" />
        <input
          ref="searchInputEl"
          :value="notesStore.searchQuery"
          type="text"
          placeholder="搜尋筆記… (Ctrl+K)"
          class="w-full rounded-lg border border-transparent bg-[var(--surface-subtle)] pl-8.5 pr-8 py-1.5 text-[13px] text-[var(--ink-primary)] placeholder:text-[var(--ink-muted)] focus:outline-none focus:border-[var(--accent)] focus:bg-[var(--surface-elevated)] transition"
          @input="notesStore.setSearchQuery(($event.target as HTMLInputElement).value)"
        />
        <button
          v-if="notesStore.searchQuery"
          type="button"
          class="absolute right-2 rounded p-0.5 text-[var(--ink-muted)] hover:text-[var(--ink-primary)] cursor-pointer"
          title="清除搜尋"
          @click="notesStore.setSearchQuery('')"
        >
          <X class="h-3.5 w-3.5" />
        </button>
      </div>

      <div class="flex items-center justify-between gap-2 px-1">
        <div class="flex items-center gap-1.5 min-w-0">
          <h2 class="text-xs font-semibold text-[var(--ink-secondary)] truncate">
            {{ isSearchActive ? `搜尋「${notesStore.searchQuery.trim()}」` : notesStore.activeViewTitle }}
          </h2>
          <span class="text-[11px] text-[var(--ink-muted)] tabular-nums shrink-0">
            {{ isSearchActive && notesStore.isSearching ? '搜尋中…' : `${rows.length} 篇` }}
          </span>
        </div>

        <div class="flex items-center gap-0.5 shrink-0">
          <div
            v-if="!isSearchActive"
            ref="sortMenuEl"
            class="relative flex items-center gap-0.5"
          >
            <button
              type="button"
              class="inline-flex items-center gap-1 rounded-md px-1.5 py-1 text-[11px] text-[var(--ink-muted)] hover:bg-[var(--surface-hover)] hover:text-[var(--ink-primary)] transition cursor-pointer"
              title="選擇排序依據"
              @click="sortMenuOpen = !sortMenuOpen"
            >
              <span>{{ activeSortLabel }}</span>
              <ChevronDown class="h-3 w-3" />
            </button>

            <button
              type="button"
              class="rounded-md p-1 text-[var(--ink-muted)] hover:bg-[var(--surface-hover)] hover:text-[var(--ink-primary)] transition cursor-pointer"
              :title="
                uiStore.noteSortDirection === 'desc'
                  ? '目前：降序（點擊切換為順序）'
                  : '目前：順序（點擊切換為降序）'
              "
              @click="uiStore.toggleNoteSortDirection()"
            >
              <ArrowDownWideNarrow
                v-if="uiStore.noteSortDirection === 'desc'"
                class="h-3.5 w-3.5"
              />
              <ArrowUpNarrowWide v-else class="h-3.5 w-3.5" />
            </button>

            <div
              v-if="sortMenuOpen"
              class="absolute right-0 top-full mt-1 z-30 w-44 rounded-xl border border-[var(--border-subtle)] bg-[var(--surface-elevated)] shadow-lg p-1.5 text-xs space-y-1"
            >
              <div class="px-2 py-1 text-[10px] font-medium text-[var(--ink-muted)]">
                排序屬性
              </div>
              <button
                v-for="opt in SORT_OPTIONS"
                :key="opt.field"
                type="button"
                class="w-full flex items-center justify-between rounded-lg px-2 py-1.5 hover:bg-[var(--surface-hover)] text-[var(--ink-primary)] cursor-pointer"
                @click="
                  uiStore.setNoteSortField(opt.field);
                  sortMenuOpen = false;
                "
              >
                <span>{{ opt.label }}</span>
                <Check
                  v-if="uiStore.noteSortField === opt.field"
                  class="h-3.5 w-3.5 text-[var(--accent)]"
                />
              </button>

              <div class="my-1 border-t border-[var(--border-subtle)]" />
              <div class="px-2 py-1 text-[10px] font-medium text-[var(--ink-muted)]">
                排列方向
              </div>
              <button
                type="button"
                class="w-full flex items-center justify-between rounded-lg px-2 py-1.5 hover:bg-[var(--surface-hover)] text-[var(--ink-primary)] cursor-pointer"
                @click="
                  uiStore.setNoteSortDirection('desc');
                  sortMenuOpen = false;
                "
              >
                <span>降序（新→舊 / Z→A）</span>
                <Check
                  v-if="uiStore.noteSortDirection === 'desc'"
                  class="h-3.5 w-3.5 text-[var(--accent)]"
                />
              </button>
              <button
                type="button"
                class="w-full flex items-center justify-between rounded-lg px-2 py-1.5 hover:bg-[var(--surface-hover)] text-[var(--ink-primary)] cursor-pointer"
                @click="
                  uiStore.setNoteSortDirection('asc');
                  sortMenuOpen = false;
                "
              >
                <span>順序（舊→新 / A→Z）</span>
                <Check
                  v-if="uiStore.noteSortDirection === 'asc'"
                  class="h-3.5 w-3.5 text-[var(--accent)]"
                />
              </button>
            </div>
          </div>

          <button
            v-if="!notesStore.isTrashView && rows.length > 0"
            type="button"
            class="rounded-md p-1 text-[var(--ink-muted)] hover:bg-[var(--surface-hover)] hover:text-[var(--accent)] transition cursor-pointer"
            title="將目前列表給 AI 閱讀"
            @click="openShareCurrentListForAi()"
          >
            <Sparkles class="h-3.5 w-3.5" />
          </button>

          <button
            v-if="rows.length > 0"
            type="button"
            class="rounded-md p-1 transition cursor-pointer"
            :class="
              multiSelectMode
                ? 'bg-[var(--accent-soft)] text-[var(--accent)]'
                : 'text-[var(--ink-muted)] hover:bg-[var(--surface-hover)] hover:text-[var(--ink-primary)]'
            "
            title="多選批次操作（或按住 Ctrl/Shift 點擊筆記）"
            @click="toggleMultiSelectMode()"
          >
            <CheckSquare class="h-3.5 w-3.5" />
          </button>
        </div>
      </div>
    </div>

    <!-- Batch Multi-Select Toolbar -->
    <div
      v-if="multiSelectMode"
      class="border-b border-[var(--border-subtle)] bg-[var(--surface-subtle)] px-3 py-2 space-y-2 text-xs shrink-0"
    >
      <div class="flex items-center justify-between gap-2">
        <span class="font-medium text-[var(--accent)] tabular-nums">
          已選 {{ selectedCount }} / {{ rows.length }} 篇
        </span>
        <div class="flex items-center gap-2 text-[11px]">
          <button
            type="button"
            class="text-[var(--accent)] hover:underline cursor-pointer"
            @click="toggleSelectAll()"
          >
            {{ allSelected ? '取消全選' : '全選' }}
          </button>
          <button
            type="button"
            class="text-[var(--ink-secondary)] hover:text-[var(--ink-primary)] cursor-pointer"
            @click="exitMultiSelect()"
          >
            完成
          </button>
        </div>
      </div>

      <div v-if="!notesStore.isTrashView" class="flex items-center gap-1.5 flex-wrap">
        <!-- Batch Move -->
        <div ref="batchMoveMenuEl" class="relative">
          <button
            type="button"
            :disabled="selectedCount === 0 || batchBusy"
            class="inline-flex items-center gap-1 rounded-lg border border-[var(--border-subtle)] bg-[var(--surface-elevated)] hover:bg-[var(--surface-hover)] px-2 py-1 text-[11px] font-medium text-[var(--ink-primary)] disabled:opacity-40 cursor-pointer"
            @click="
              batchTagMenuOpen = false;
              batchMoveMenuOpen = !batchMoveMenuOpen;
            "
          >
            <FolderInput class="h-3 w-3 text-[var(--accent)]" />
            <span>移動</span>
          </button>

          <div
            v-if="batchMoveMenuOpen"
            class="absolute left-0 top-full mt-1 z-30 w-52 max-h-60 overflow-y-auto rounded-xl border border-[var(--border-subtle)] bg-[var(--surface-elevated)] shadow-lg p-1 text-xs space-y-0.5"
          >
            <button
              type="button"
              class="w-full flex items-center gap-1.5 rounded-lg px-2.5 py-1.5 text-left text-[var(--ink-primary)] hover:bg-[var(--surface-hover)] cursor-pointer"
              @click="handleBatchMove(null, '未分類')"
            >
              <Inbox class="h-3.5 w-3.5 shrink-0 text-[var(--ink-muted)]" />
              <span class="truncate">未分類</span>
            </button>
            <button
              v-for="opt in notesStore.flatNotebookOptions"
              :key="opt.id"
              type="button"
              class="w-full text-left rounded-lg px-2.5 py-1.5 text-[var(--ink-primary)] hover:bg-[var(--surface-hover)] truncate cursor-pointer"
              @click="handleBatchMove(opt.id, opt.label.trim())"
            >
              {{ opt.label }}
            </button>
          </div>
        </div>

        <!-- Batch Add Tag -->
        <div ref="batchTagMenuEl" class="relative">
          <button
            type="button"
            :disabled="selectedCount === 0 || batchBusy"
            class="inline-flex items-center gap-1 rounded-lg border border-[var(--border-subtle)] bg-[var(--surface-elevated)] hover:bg-[var(--surface-hover)] px-2 py-1 text-[11px] font-medium text-[var(--ink-primary)] disabled:opacity-40 cursor-pointer"
            @click="
              batchMoveMenuOpen = false;
              batchTagMenuOpen = !batchTagMenuOpen;
            "
          >
            <Tag class="h-3 w-3 text-[var(--accent)]" />
            <span>加標籤</span>
          </button>

          <div
            v-if="batchTagMenuOpen"
            class="absolute left-0 top-full mt-1 z-30 w-52 rounded-xl border border-[var(--border-subtle)] bg-[var(--surface-elevated)] shadow-lg p-2 text-xs space-y-1.5"
          >
            <form class="flex items-center gap-1" @submit.prevent="handleBatchAddTag(batchTagInput)">
              <input
                v-model="batchTagInput"
                type="text"
                placeholder="輸入新標籤或篩選…"
                class="flex-1 min-w-0 rounded-lg border border-[var(--border-subtle)] bg-[var(--surface-subtle)] px-2 py-1 text-[11px] text-[var(--ink-primary)] placeholder:text-[var(--ink-muted)] focus:outline-none focus:border-[var(--accent)]"
              />
              <button
                type="submit"
                :disabled="!batchTagInput.trim()"
                class="rounded-lg bg-[var(--accent)] hover:bg-[var(--accent-hover)] text-white px-2 py-1 text-[11px] font-medium disabled:opacity-40 cursor-pointer"
              >
                套用
              </button>
            </form>
            <div v-if="filteredBatchTags.length > 0" class="max-h-40 overflow-y-auto space-y-0.5 pt-1 border-t border-[var(--border-subtle)]">
              <button
                v-for="t in filteredBatchTags"
                :key="t.id"
                type="button"
                class="w-full text-left rounded-lg px-2 py-1 text-[11px] text-[var(--ink-secondary)] hover:bg-[var(--surface-hover)] hover:text-[var(--ink-primary)] truncate cursor-pointer"
                @click="handleBatchAddTag(t.name)"
              >
                # {{ t.name }}
              </button>
            </div>
          </div>
        </div>

        <button
          type="button"
          :disabled="selectedCount < 2 || batchBusy"
          class="inline-flex items-center gap-1 rounded-lg border border-[var(--border-subtle)] bg-[var(--surface-elevated)] hover:bg-[var(--surface-hover)] px-2 py-1 text-[11px] font-medium text-[var(--ink-primary)] disabled:opacity-40 cursor-pointer"
          @click="openMergeNotes"
        >
          <GitMerge class="h-3 w-3" aria-hidden="true" />
          <span>合併</span>
        </button>

        <button
          type="button"
          :disabled="selectedCount === 0 || batchBusy"
          class="inline-flex items-center gap-1 rounded-lg border border-[var(--border-subtle)] bg-[var(--surface-elevated)] hover:bg-[var(--surface-hover)] px-2 py-1 text-[11px] font-medium text-[var(--ink-primary)] disabled:opacity-40 cursor-pointer"
          @click="openShareSelectedForAi()"
        >
          <Sparkles class="h-3 w-3 text-[var(--accent)]" aria-hidden="true" />
          <span>給 AI</span>
        </button>

        <!-- Batch Trash -->
        <button
          type="button"
          :disabled="selectedCount === 0 || batchBusy"
          class="inline-flex items-center gap-1 rounded-lg border border-[var(--border-subtle)] bg-[var(--surface-elevated)] hover:bg-rose-500/10 px-2 py-1 text-[11px] font-medium text-rose-600 dark:text-rose-400 disabled:opacity-40 cursor-pointer"
          @click="handleBatchTrash()"
        >
          <Trash2 class="h-3 w-3" />
          <span>刪除</span>
        </button>
      </div>

      <div v-else class="flex items-center gap-1.5 flex-wrap">
        <button
          type="button"
          :disabled="selectedCount === 0 || batchBusy"
          class="inline-flex items-center gap-1 rounded-lg border border-[var(--border-subtle)] bg-[var(--surface-elevated)] hover:bg-[var(--surface-hover)] px-2.5 py-1 text-[11px] font-medium text-[var(--ink-primary)] disabled:opacity-40 cursor-pointer"
          @click="handleBatchRestore()"
        >
          <RotateCcw class="h-3 w-3 text-[var(--accent-bookmark)]" />
          <span>批次還原</span>
        </button>

        <button
          type="button"
          :disabled="selectedCount === 0 || batchBusy"
          class="inline-flex items-center gap-1 rounded-lg bg-rose-600/90 hover:bg-rose-600 text-white px-2.5 py-1 text-[11px] font-medium disabled:opacity-40 cursor-pointer"
          @click="requestBatchDeletePermanent()"
        >
          <Trash2 class="h-3 w-3" />
          <span>永久刪除</span>
        </button>
      </div>
    </div>

    <!-- Virtualized Note List -->
    <div
      ref="scrollContainerEl"
      class="flex-1 min-h-0 overflow-y-auto"
      @scroll="handleScroll"
    >
      <div
        v-if="rows.length === 0"
        class="h-full flex flex-col items-center justify-center p-6 text-center text-xs text-[var(--ink-muted)] space-y-2.5"
      >
        <p v-if="isSearchActive">找不到符合「{{ notesStore.searchQuery.trim() }}」的筆記</p>
        <p v-else-if="notesStore.isTrashView">垃圾桶目前是空的</p>
        <p v-else>這個分類目前沒有筆記</p>
        <button
          v-if="!isSearchActive && !notesStore.isTrashView"
          type="button"
          class="rounded-lg bg-[var(--accent-soft)] text-[var(--accent)] px-3 py-1.5 font-medium hover:opacity-90 transition cursor-pointer"
          @click="notesStore.createNewNote()"
        >
          + 建立第一篇筆記
        </button>
      </div>

      <div v-else class="relative w-full" :style="{ height: `${totalHeight}px` }">
        <div
          v-for="(entry, idx) in visibleWindow.items"
          :key="entry.id"
          class="group absolute left-0 right-0 px-2 py-0.5"
          :style="{
            top: `${(visibleWindow.start + idx) * ITEM_HEIGHT}px`,
            height: `${ITEM_HEIGHT}px`,
          }"
        >
          <button
            type="button"
            class="relative w-full h-full text-left rounded-lg px-3 py-2.5 border-b border-[var(--border-subtle)]/60 transition flex flex-col justify-between cursor-pointer select-none overflow-hidden"
            :class="
              (multiSelectMode ? selectedIds.has(entry.id) : notesStore.activeNote?.id === entry.id)
                ? 'bg-[var(--surface-active)] border-b-transparent'
                : 'hover:bg-[var(--surface-hover)]/70'
            "
            @click="handleRowClick(entry, $event)"
          >
            <span
              v-if="multiSelectMode ? selectedIds.has(entry.id) : notesStore.activeNote?.id === entry.id"
              class="absolute left-0 top-2 bottom-2 w-[3px] rounded-r-full bg-[var(--accent)]"
            />

            <div
              class="flex items-center justify-between gap-1.5"
              :class="{ 'pr-8': !multiSelectMode && !entry.data.isTrashed }"
            >
              <div class="flex items-center gap-1.5 min-w-0">
                <span
                  v-if="multiSelectMode"
                  class="h-4 w-4 rounded border flex items-center justify-center shrink-0 transition"
                  :class="
                    selectedIds.has(entry.id)
                      ? 'bg-[var(--accent)] border-[var(--accent)] text-white'
                      : 'border-[var(--border-strong)] bg-[var(--surface-elevated)]'
                  "
                >
                  <Check v-if="selectedIds.has(entry.id)" class="h-3 w-3" />
                </span>
                <Pin
                  v-if="entry.data.isPinned"
                  class="h-3 w-3 shrink-0 text-[var(--accent)]"
                />
                <span class="truncate text-[13.5px] font-medium text-[var(--ink-primary)]">
                  {{ entry.data.title || '未命名筆記' }}
                </span>
              </div>
              <span
                v-if="entry.kind === 'note' && entry.data.editorMode !== 'wysiwyg'"
                class="shrink-0 rounded px-1.5 py-0.2 text-[10px] font-mono bg-[var(--surface-subtle)] text-[var(--ink-muted)]"
              >
                {{ entry.data.editorMode === 'markdown' ? 'MD' : 'HTML' }}
              </span>
            </div>

            <p
              v-if="entry.kind === 'hit'"
              class="text-xs text-[var(--ink-secondary)] line-clamp-1 leading-relaxed [&_mark]:bg-amber-300/45 dark:[&_mark]:bg-amber-400/30 [&_mark]:text-[var(--ink-primary)] [&_mark]:rounded-xs [&_mark]:px-0.5"
              v-html="sanitizeSnippet(entry.data.snippet) || '（無內容摘要）'"
            />
            <p
              v-else
              class="text-xs text-[var(--ink-secondary)] line-clamp-1 leading-relaxed"
            >
              {{ entry.data.excerpt || '（空白筆記）' }}
            </p>

            <div class="flex items-center justify-between text-[11px] text-[var(--ink-muted)]">
              <span>
                {{
                  entry.kind === 'note' && uiStore.noteSortField === 'createdAt'
                    ? `建立於 ${formatRelativeTimeZh(entry.data.createdAt)}`
                    : formatRelativeTimeZh(entry.data.updatedAt)
                }}
              </span>
              <span v-if="entry.data.isTrashed" class="text-rose-500">位於垃圾桶</span>
            </div>
          </button>
          <button
            v-if="!multiSelectMode && !entry.data.isTrashed"
            type="button"
            class="absolute right-4 top-2 flex h-7 w-7 items-center justify-center rounded-md text-[var(--ink-muted)] opacity-0 pointer-events-none transition group-hover:opacity-100 group-hover:pointer-events-auto group-focus-within:opacity-100 group-focus-within:pointer-events-auto hover:bg-[var(--surface-hover)] hover:text-rose-500 focus-visible:text-rose-500 cursor-pointer disabled:cursor-wait"
            :disabled="batchBusy"
            :aria-label="`將「${entry.data.title || '未命名筆記'}」移至垃圾桶`"
            title="移至垃圾桶"
            @click="handleTrashNote(entry.id)"
          >
            <Trash2 class="h-3.5 w-3.5" aria-hidden="true" />
          </button>
        </div>
      </div>
    </div>
    <MergeNotesModal
      v-if="mergeNotes"
      :notes="mergeNotes"
      :busy="batchBusy"
      :error="mergeError"
      @close="mergeNotes = null"
      @merge="handleMergeNotes"
    />
  </section>
</template>
