<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref, watch } from 'vue';
import {
  ArrowDownWideNarrow,
  ArrowUpNarrowWide,
  Check,
  ChevronDown,
  Pin,
  Search,
  X,
} from 'lucide-vue-next';
import type { NoteListItem, SearchHit } from '@mynote/shared';
import { useNotesStore } from '@/stores/notes';
import { useUiStore, type NoteSortField } from '@/stores/ui';
import { formatRelativeTimeZh, sanitizeSnippet } from '@/utils/content';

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
const scrollTop = ref(0);
const viewportHeight = ref(600);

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

function handleOutsideSortClick(event: MouseEvent) {
  if (
    sortMenuOpen.value &&
    sortMenuEl.value &&
    !sortMenuEl.value.contains(event.target as Node)
  ) {
    sortMenuOpen.value = false;
  }
}

onMounted(() => {
  window.addEventListener('mousedown', handleOutsideSortClick);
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
  window.removeEventListener('mousedown', handleOutsideSortClick);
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

        <div
          v-if="!isSearchActive"
          ref="sortMenuEl"
          class="relative flex items-center gap-0.5 shrink-0"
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
            class="w-full h-full text-left rounded-xl p-2.5 border transition flex flex-col justify-between cursor-pointer"
            :class="
              notesStore.activeNote?.id === entry.id
                ? 'border-indigo-500/50 bg-indigo-50/70 dark:bg-indigo-950/40 shadow-2xs'
                : 'border-transparent hover:bg-neutral-100/80 dark:hover:bg-neutral-900/80'
            "
            @click="notesStore.selectNote(entry.id)"
          >
            <div class="flex items-center justify-between gap-1.5">
              <div class="flex items-center gap-1.5 min-w-0">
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
