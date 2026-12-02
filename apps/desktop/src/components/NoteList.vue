<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref, watch } from 'vue';
import {
  ArrowDownWideNarrow,
  ArrowUpNarrowWide,
  Check,
  CheckSquare,
  ChevronDown,
  FolderInput,
  Inbox,
  Pin,
  RotateCcw,
  Search,
  Tag,
  Trash2,
  X,
} from 'lucide-vue-next';
import type { NoteListItem, SearchHit } from '@mynote/shared';
import { useNotesStore } from '@/stores/notes';
import { useUiStore, type NoteSortField } from '@/stores/ui';
import { formatRelativeTimeZh, sanitizeSnippet } from '@/utils/content';

const emit = defineEmits<{
  requestBatchDeletePermanent: [ids: string[], onDone: () => void];
}>();

const ITEM_HEIGHT = 92;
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
  void notesStore.selectNote(entry.id);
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
  <section class="w-72 shrink-0 h-full flex flex-col border-r border-neutral-200 dark:border-neutral-800 bg-white dark:bg-neutral-950">
    <!-- Search & Header -->
    <div class="p-3 space-y-2.5 border-b border-neutral-200/80 dark:border-neutral-800">
      <div class="relative flex items-center">
        <Search class="h-4 w-4 text-neutral-400 absolute left-3 pointer-events-none" />
        <input
          ref="searchInputEl"
          :value="notesStore.searchQuery"
          type="text"
          placeholder="搜尋筆記… (Ctrl+K)"
          class="w-full rounded-xl border border-neutral-200 dark:border-neutral-800 bg-neutral-100/80 dark:bg-neutral-900 pl-9 pr-8 py-1.5 text-sm placeholder:text-neutral-400 focus:outline-none focus:ring-2 focus:ring-indigo-500 focus:bg-white dark:focus:bg-neutral-950 transition"
          @input="notesStore.setSearchQuery(($event.target as HTMLInputElement).value)"
        />
        <button
          v-if="notesStore.searchQuery"
          type="button"
          class="absolute right-2 rounded p-0.5 text-neutral-400 hover:text-neutral-700 dark:hover:text-neutral-200"
          title="清除搜尋"
          @click="notesStore.setSearchQuery('')"
        >
          <X class="h-3.5 w-3.5" />
        </button>
      </div>

      <div class="flex items-center justify-between gap-2 px-1">
        <div class="flex items-center gap-1.5 min-w-0">
          <h2 class="text-xs font-semibold text-neutral-600 dark:text-neutral-300 truncate">
            {{ isSearchActive ? `搜尋「${notesStore.searchQuery.trim()}」` : notesStore.activeViewTitle }}
          </h2>
          <span class="text-[11px] text-neutral-400 tabular-nums shrink-0">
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
              class="inline-flex items-center gap-1 rounded-lg px-1.5 py-1 text-[11px] text-neutral-500 hover:bg-neutral-100 dark:hover:bg-neutral-900 hover:text-neutral-800 dark:hover:text-neutral-200 transition cursor-pointer"
              title="選擇排序依據"
              @click="sortMenuOpen = !sortMenuOpen"
            >
              <span>{{ activeSortLabel }}</span>
              <ChevronDown class="h-3 w-3" />
            </button>

            <button
              type="button"
              class="rounded-lg p-1 text-neutral-500 hover:bg-neutral-100 dark:hover:bg-neutral-900 hover:text-indigo-600 dark:hover:text-indigo-400 transition cursor-pointer"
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
              class="absolute right-0 top-full mt-1 z-30 w-44 rounded-xl border border-neutral-200 dark:border-neutral-800 bg-white dark:bg-neutral-900 shadow-xl p-1.5 text-xs space-y-1"
            >
              <div class="px-2 py-1 text-[10px] font-medium text-neutral-400">
                排序屬性
              </div>
              <button
                v-for="opt in SORT_OPTIONS"
                :key="opt.field"
                type="button"
                class="w-full flex items-center justify-between rounded-lg px-2 py-1.5 hover:bg-neutral-100 dark:hover:bg-neutral-800 text-neutral-700 dark:text-neutral-200 cursor-pointer"
                @click="
                  uiStore.setNoteSortField(opt.field);
                  sortMenuOpen = false;
                "
              >
                <span>{{ opt.label }}</span>
                <Check
                  v-if="uiStore.noteSortField === opt.field"
                  class="h-3.5 w-3.5 text-indigo-600 dark:text-indigo-400"
                />
              </button>

              <div class="my-1 border-t border-neutral-100 dark:border-neutral-800" />
              <div class="px-2 py-1 text-[10px] font-medium text-neutral-400">
                排列方向
              </div>
              <button
                type="button"
                class="w-full flex items-center justify-between rounded-lg px-2 py-1.5 hover:bg-neutral-100 dark:hover:bg-neutral-800 text-neutral-700 dark:text-neutral-200 cursor-pointer"
                @click="
                  uiStore.setNoteSortDirection('desc');
                  sortMenuOpen = false;
                "
              >
                <span>降序（新→舊 / Z→A）</span>
                <Check
                  v-if="uiStore.noteSortDirection === 'desc'"
                  class="h-3.5 w-3.5 text-indigo-600 dark:text-indigo-400"
                />
              </button>
              <button
                type="button"
                class="w-full flex items-center justify-between rounded-lg px-2 py-1.5 hover:bg-neutral-100 dark:hover:bg-neutral-800 text-neutral-700 dark:text-neutral-200 cursor-pointer"
                @click="
                  uiStore.setNoteSortDirection('asc');
                  sortMenuOpen = false;
                "
              >
                <span>順序（舊→新 / A→Z）</span>
                <Check
                  v-if="uiStore.noteSortDirection === 'asc'"
                  class="h-3.5 w-3.5 text-indigo-600 dark:text-indigo-400"
                />
              </button>
            </div>
          </div>

          <button
            v-if="rows.length > 0"
            type="button"
            class="rounded-lg p-1 transition cursor-pointer"
            :class="
              multiSelectMode
                ? 'bg-indigo-50 dark:bg-indigo-950/60 text-indigo-600 dark:text-indigo-400'
                : 'text-neutral-500 hover:bg-neutral-100 dark:hover:bg-neutral-900 hover:text-indigo-600 dark:hover:text-indigo-400'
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
      class="border-b border-neutral-200 dark:border-neutral-800 bg-indigo-50/60 dark:bg-indigo-950/25 px-3 py-2 space-y-2 text-xs shrink-0"
    >
      <div class="flex items-center justify-between gap-2">
        <span class="font-medium text-indigo-700 dark:text-indigo-300 tabular-nums">
          已選 {{ selectedCount }} / {{ rows.length }} 篇
        </span>
        <div class="flex items-center gap-2 text-[11px]">
          <button
            type="button"
            class="text-indigo-600 dark:text-indigo-400 hover:underline cursor-pointer"
            @click="toggleSelectAll()"
          >
            {{ allSelected ? '取消全選' : '全選' }}
          </button>
          <button
            type="button"
            class="text-neutral-500 hover:text-neutral-800 dark:hover:text-neutral-200 cursor-pointer"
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
            class="inline-flex items-center gap-1 rounded-lg border border-neutral-200 dark:border-neutral-700 bg-white dark:bg-neutral-900 hover:bg-neutral-100 dark:hover:bg-neutral-800 px-2 py-1 text-[11px] font-medium text-neutral-700 dark:text-neutral-200 disabled:opacity-40 cursor-pointer"
            @click="
              batchTagMenuOpen = false;
              batchMoveMenuOpen = !batchMoveMenuOpen;
            "
          >
            <FolderInput class="h-3 w-3 text-indigo-500" />
            <span>移動</span>
          </button>

          <div
            v-if="batchMoveMenuOpen"
            class="absolute left-0 top-full mt-1 z-30 w-52 max-h-60 overflow-y-auto rounded-xl border border-neutral-200 dark:border-neutral-800 bg-white dark:bg-neutral-900 shadow-xl p-1 text-xs space-y-0.5"
          >
            <button
              type="button"
              class="w-full flex items-center gap-1.5 rounded-lg px-2.5 py-1.5 text-left text-neutral-800 dark:text-neutral-100 hover:bg-neutral-100 dark:hover:bg-neutral-800 cursor-pointer"
              @click="handleBatchMove(null, '未分類')"
            >
              <Inbox class="h-3.5 w-3.5 shrink-0 text-neutral-400" />
              <span class="truncate">未分類</span>
            </button>
            <button
              v-for="opt in notesStore.flatNotebookOptions"
              :key="opt.id"
              type="button"
              class="w-full text-left rounded-lg px-2.5 py-1.5 text-neutral-800 dark:text-neutral-100 hover:bg-neutral-100 dark:hover:bg-neutral-800 truncate cursor-pointer"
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
            class="inline-flex items-center gap-1 rounded-lg border border-neutral-200 dark:border-neutral-700 bg-white dark:bg-neutral-900 hover:bg-neutral-100 dark:hover:bg-neutral-800 px-2 py-1 text-[11px] font-medium text-neutral-700 dark:text-neutral-200 disabled:opacity-40 cursor-pointer"
            @click="
              batchMoveMenuOpen = false;
              batchTagMenuOpen = !batchTagMenuOpen;
            "
          >
            <Tag class="h-3 w-3 text-indigo-500" />
            <span>加標籤</span>
          </button>

          <div
            v-if="batchTagMenuOpen"
            class="absolute left-0 top-full mt-1 z-30 w-52 rounded-xl border border-neutral-200 dark:border-neutral-800 bg-white dark:bg-neutral-900 shadow-xl p-2 text-xs space-y-1.5"
          >
            <form class="flex items-center gap-1" @submit.prevent="handleBatchAddTag(batchTagInput)">
              <input
                v-model="batchTagInput"
                type="text"
                placeholder="輸入新標籤或篩選…"
                class="flex-1 min-w-0 rounded-lg border border-neutral-300 dark:border-neutral-700 bg-neutral-50 dark:bg-neutral-950 px-2 py-1 text-[11px] focus:outline-none focus:ring-2 focus:ring-indigo-500"
              />
              <button
                type="submit"
                :disabled="!batchTagInput.trim()"
                class="rounded-lg bg-indigo-600 text-white px-2 py-1 text-[11px] font-medium disabled:opacity-40 cursor-pointer"
              >
                套用
              </button>
            </form>
            <div v-if="filteredBatchTags.length > 0" class="max-h-40 overflow-y-auto space-y-0.5 pt-1 border-t border-neutral-100 dark:border-neutral-800">
              <button
                v-for="t in filteredBatchTags"
                :key="t.id"
                type="button"
                class="w-full text-left rounded-lg px-2 py-1 text-[11px] text-neutral-700 dark:text-neutral-200 hover:bg-indigo-50 dark:hover:bg-indigo-950/50 truncate cursor-pointer"
                @click="handleBatchAddTag(t.name)"
              >
                # {{ t.name }}
              </button>
            </div>
          </div>
        </div>

        <!-- Batch Trash -->
        <button
          type="button"
          :disabled="selectedCount === 0 || batchBusy"
          class="inline-flex items-center gap-1 rounded-lg border border-rose-200 dark:border-rose-900/70 bg-white dark:bg-neutral-900 hover:bg-rose-50 dark:hover:bg-rose-950/40 px-2 py-1 text-[11px] font-medium text-rose-600 dark:text-rose-400 disabled:opacity-40 cursor-pointer"
          @click="handleBatchTrash()"
        >
          <Trash2 class="h-3 w-3" />
          <span>移至垃圾桶</span>
        </button>
      </div>

      <div v-else class="flex items-center gap-1.5 flex-wrap">
        <button
          type="button"
          :disabled="selectedCount === 0 || batchBusy"
          class="inline-flex items-center gap-1 rounded-lg border border-neutral-200 dark:border-neutral-700 bg-white dark:bg-neutral-900 hover:bg-neutral-100 dark:hover:bg-neutral-800 px-2.5 py-1 text-[11px] font-medium text-neutral-700 dark:text-neutral-200 disabled:opacity-40 cursor-pointer"
          @click="handleBatchRestore()"
        >
          <RotateCcw class="h-3 w-3 text-emerald-500" />
          <span>批次還原</span>
        </button>

        <button
          type="button"
          :disabled="selectedCount === 0 || batchBusy"
          class="inline-flex items-center gap-1 rounded-lg bg-rose-600 hover:bg-rose-700 text-white px-2.5 py-1 text-[11px] font-medium disabled:opacity-40 cursor-pointer"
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
        class="h-full flex flex-col items-center justify-center p-6 text-center text-xs text-neutral-400 space-y-2"
      >
        <p v-if="isSearchActive">找不到符合「{{ notesStore.searchQuery.trim() }}」的筆記</p>
        <p v-else-if="notesStore.isTrashView">垃圾桶目前是空的</p>
        <p v-else>這個分類目前沒有筆記</p>
        <button
          v-if="!isSearchActive && !notesStore.isTrashView"
          type="button"
          class="rounded-lg bg-indigo-50 dark:bg-indigo-950/60 text-indigo-600 dark:text-indigo-300 px-3 py-1.5 font-medium hover:bg-indigo-100 dark:hover:bg-indigo-900/60 transition cursor-pointer"
          @click="notesStore.createNewNote()"
        >
          + 建立第一篇筆記
        </button>
      </div>

      <div v-else class="relative w-full" :style="{ height: `${totalHeight}px` }">
        <div
          v-for="(entry, idx) in visibleWindow.items"
          :key="entry.id"
          class="absolute left-0 right-0 px-2 py-1"
          :style="{
            top: `${(visibleWindow.start + idx) * ITEM_HEIGHT}px`,
            height: `${ITEM_HEIGHT}px`,
          }"
        >
          <button
            type="button"
            class="w-full h-full text-left rounded-xl p-2.5 border transition flex flex-col justify-between cursor-pointer select-none"
            :class="
              multiSelectMode
                ? selectedIds.has(entry.id)
                  ? 'border-indigo-500/60 bg-indigo-50/80 dark:bg-indigo-950/45 shadow-2xs'
                  : 'border-transparent hover:bg-neutral-100/80 dark:hover:bg-neutral-900/80'
                : notesStore.activeNote?.id === entry.id
                  ? 'border-indigo-500/50 bg-indigo-50/70 dark:bg-indigo-950/40 shadow-2xs'
                  : 'border-transparent hover:bg-neutral-100/80 dark:hover:bg-neutral-900/80'
            "
            @click="handleRowClick(entry, $event)"
          >
            <div class="flex items-center justify-between gap-1.5">
              <div class="flex items-center gap-1.5 min-w-0">
                <span
                  v-if="multiSelectMode"
                  class="h-4 w-4 rounded border flex items-center justify-center shrink-0 transition"
                  :class="
                    selectedIds.has(entry.id)
                      ? 'bg-indigo-600 border-indigo-600 text-white'
                      : 'border-neutral-300 dark:border-neutral-600 bg-white dark:bg-neutral-900'
                  "
                >
                  <Check v-if="selectedIds.has(entry.id)" class="h-3 w-3" />
                </span>
                <Pin
                  v-if="entry.data.isPinned"
                  class="h-3.5 w-3.5 shrink-0 text-amber-500"
                />
                <span class="truncate text-sm font-medium text-neutral-900 dark:text-neutral-100">
                  {{ entry.data.title || '未命名筆記' }}
                </span>
              </div>
              <span
                v-if="entry.kind === 'note' && entry.data.editorMode !== 'wysiwyg'"
                class="shrink-0 rounded px-1.5 py-0.2 text-[10px] font-mono uppercase bg-neutral-200/80 dark:bg-neutral-800 text-neutral-600 dark:text-neutral-400"
              >
                {{ entry.data.editorMode === 'markdown' ? 'MD' : 'HTML' }}
              </span>
            </div>

            <p
              v-if="entry.kind === 'hit'"
              class="text-xs text-neutral-500 dark:text-neutral-400 line-clamp-1 leading-relaxed [&_mark]:bg-amber-200 [&_mark]:text-neutral-900 [&_mark]:rounded-xs [&_mark]:px-0.5"
              v-html="sanitizeSnippet(entry.data.snippet) || '（無內容摘要）'"
            />
            <p
              v-else
              class="text-xs text-neutral-500 dark:text-neutral-400 line-clamp-1 leading-relaxed"
            >
              {{ entry.data.excerpt || '（空白筆記）' }}
            </p>

            <div class="flex items-center justify-between text-[11px] text-neutral-400">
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
        </div>
      </div>
    </div>
  </section>
</template>
