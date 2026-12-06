<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref, watch } from 'vue';
import { open as openExternalUrl } from '@tauri-apps/plugin-shell';
import {
  Check,
  ChevronDown,
  ChevronUp,
  Copy,
  Download,
  ExternalLink,
  Loader2,
  Sparkles,
  X,
} from 'lucide-vue-next';
import type { Note, NoteListItem } from '@mynote/shared';
import * as api from '@/api/tauri';
import { useNotesStore } from '@/stores/notes';
import { useUiStore } from '@/stores/ui';
import {
  AI_DESTINATIONS,
  AI_PROMPT_PRESETS,
  buildAiExportFilename,
  buildNotebookPathMap,
  collectDescendantNotebookIds,
  computeAiBundleStats,
  exportAiBundleToFile,
  formatNotesForAi,
  type AiDestination,
  type AiPromptPresetId,
  type AiShareScope,
} from '@/utils/aiExport';

const FETCH_BATCH_SIZE = 16;
const PREVIEW_CHAR_LIMIT = 2000;

const props = defineProps<{
  scope: AiShareScope;
}>();

const emit = defineEmits<{
  close: [];
}>();

const notesStore = useNotesStore();
const uiStore = useUiStore();

const dialog = ref<HTMLDialogElement | null>(null);
const loading = ref(true);
const loadError = ref<string | null>(null);
const loadedNotes = ref<Note[]>([]);

const includeSubNotebooks = ref(true);
const includeMetadata = ref(true);
const includeToc = ref(true);
const promptPreset = ref<AiPromptPresetId>('none');
const showPreview = ref(false);
const exporting = ref(false);
const copiedFeedback = ref(false);

let loadSeq = 0;
let copiedTimer: ReturnType<typeof setTimeout> | null = null;

const descendantNotebookIds = computed(() => {
  if (props.scope.kind !== 'notebook') return [];
  return collectDescendantNotebookIds(notesStore.notebooks, props.scope.notebookId);
});

const descendantCount = computed(() => Math.max(0, descendantNotebookIds.value.length - 1));

const scopeBadgeLabel = computed(() => {
  switch (props.scope.kind) {
    case 'note':
      return `單篇筆記：${props.scope.title || '未命名筆記'}`;
    case 'notebook':
      return `筆記本：${props.scope.name}`;
    case 'tag':
      return `標籤：#${props.scope.name}`;
    case 'selection':
      return props.scope.label;
  }
});

const scopeTitleLabel = computed(() => {
  switch (props.scope.kind) {
    case 'note':
      return props.scope.title || '未命名筆記';
    case 'notebook':
      return props.scope.name;
    case 'tag':
      return `#${props.scope.name}`;
    case 'selection':
      return props.scope.label;
  }
});

const notebookPathMap = computed(() => buildNotebookPathMap(notesStore.notebooks));

const formattedText = computed(() =>
  formatNotesForAi(loadedNotes.value, {
    includeMetadata: includeMetadata.value,
    includeToc: includeToc.value,
    promptPreset: promptPreset.value,
    scopeLabel: scopeTitleLabel.value,
    notebookPathMap: notebookPathMap.value,
  }),
);

const stats = computed(() => computeAiBundleStats(formattedText.value, loadedNotes.value.length));

const sizeRecommendation = computed(() => {
  if (stats.value.sizeLevel === 'very-long') {
    return {
      tone: 'border-amber-500/30 bg-amber-500/10 text-amber-800 dark:text-amber-300',
      text: '內容龐大，建議使用「匯出 AI 知識檔 (.md)」上傳至 ChatGPT / Claude / Gemini / NotebookLM，效果最穩定。',
    };
  }
  if (stats.value.sizeLevel === 'long') {
    return {
      tone: 'border-[var(--border-subtle)] bg-[var(--surface-subtle)] text-[var(--ink-secondary)]',
      text: '篇幅較長，建議使用「匯出 AI 知識檔 (.md)」上傳至對話或 Projects / Gems / NotebookLM。',
    };
  }
  return {
    tone: 'border-[var(--accent)]/25 bg-[var(--accent-soft)] text-[var(--ink-primary)]',
    text: '篇幅適中，可直接複製並貼給 ChatGPT / Gemini / Claude 提問。',
  };
});

const previewExcerpt = computed(() => {
  if (formattedText.value.length <= PREVIEW_CHAR_LIMIT) return formattedText.value;
  return `${formattedText.value.slice(0, PREVIEW_CHAR_LIMIT)}\n\n…（僅顯示前 ${PREVIEW_CHAR_LIMIT.toLocaleString()} 字，完整共 ${formattedText.value.length.toLocaleString()} 字）`;
});

const hasContent = computed(() => !loading.value && !loadError.value && loadedNotes.value.length > 0);

async function fetchNotesInBatches(noteIds: readonly string[]): Promise<Note[]> {
  const results: Note[] = [];
  for (let i = 0; i < noteIds.length; i += FETCH_BATCH_SIZE) {
    const chunk = noteIds.slice(i, i + FETCH_BATCH_SIZE);
    const settled = await Promise.allSettled(chunk.map((id) => api.getNote(id)));
    for (const entry of settled) {
      if (entry.status === 'fulfilled') {
        results.push(entry.value);
      }
    }
  }
  return results;
}

function sortListItems(items: NoteListItem[]): NoteListItem[] {
  return [...items].sort((a, b) => {
    if (a.isPinned !== b.isPinned) return a.isPinned ? -1 : 1;
    return b.updatedAt.localeCompare(a.updatedAt);
  });
}

async function loadNotes() {
  const seq = ++loadSeq;
  loading.value = true;
  loadError.value = null;

  try {
    await notesStore.flushPendingSave();
    let notes: Note[] = [];

    if (props.scope.kind === 'note') {
      const active = notesStore.activeNote;
      if (active && active.id === props.scope.noteId) {
        notes = [active];
      } else {
        notes = [await api.getNote(props.scope.noteId)];
      }
    } else if (props.scope.kind === 'notebook') {
      const targetIds = includeSubNotebooks.value
        ? descendantNotebookIds.value
        : [props.scope.notebookId];
      const listBatches = await Promise.all(
        targetIds.map((notebookId) => api.listNotes({ notebookId, limit: 5000 })),
      );
      const uniqueById = new Map<string, NoteListItem>();
      for (const batch of listBatches) {
        for (const item of batch) {
          uniqueById.set(item.id, item);
        }
      }
      const orderedIds = sortListItems([...uniqueById.values()]).map((item) => item.id);
      notes = await fetchNotesInBatches(orderedIds);
    } else if (props.scope.kind === 'tag') {
      const items = await api.listNotes({ tagId: props.scope.tagId, limit: 5000 });
      const orderedIds = sortListItems(items).map((item) => item.id);
      notes = await fetchNotesInBatches(orderedIds);
    } else {
      notes = await fetchNotesInBatches(props.scope.noteIds);
    }

    if (seq !== loadSeq) return;
    loadedNotes.value = notes;
  } catch (err) {
    if (seq !== loadSeq) return;
    loadError.value = err instanceof Error ? err.message : String(err);
    loadedNotes.value = [];
  } finally {
    if (seq === loadSeq) {
      loading.value = false;
    }
  }
}

function markCopied() {
  copiedFeedback.value = true;
  if (copiedTimer) clearTimeout(copiedTimer);
  copiedTimer = setTimeout(() => {
    copiedFeedback.value = false;
  }, 1800);
}

async function copyContentOnly() {
  if (!hasContent.value) return;
  try {
    await navigator.clipboard.writeText(formattedText.value);
    markCopied();
    uiStore.showToast(
      `已複製 ${stats.value.noteCount} 篇筆記內容（約 ${stats.value.estimatedTokens.toLocaleString()} tokens）`,
      'success',
    );
  } catch (err) {
    uiStore.showToast(
      `複製失敗：${err instanceof Error ? err.message : String(err)}`,
      'error',
    );
  }
}

async function handleExportMarkdown() {
  if (!hasContent.value || exporting.value) return;
  exporting.value = true;
  try {
    const filename = buildAiExportFilename(props.scope, includeSubNotebooks.value);
    const saved = await exportAiBundleToFile(formattedText.value, filename);
    if (saved) {
      uiStore.showToast(`已匯出 AI 知識檔（共 ${stats.value.noteCount} 篇）`, 'success');
    }
  } catch (err) {
    uiStore.showToast(
      `匯出失敗：${err instanceof Error ? err.message : String(err)}`,
      'error',
    );
  } finally {
    exporting.value = false;
  }
}

async function copyAndOpenAi(dest: AiDestination) {
  if (!hasContent.value) return;
  try {
    await navigator.clipboard.writeText(formattedText.value);
    markCopied();
  } catch (err) {
    uiStore.showToast(
      `複製到剪貼簿失敗：${err instanceof Error ? err.message : String(err)}`,
      'error',
    );
    return;
  }

  try {
    await openExternalUrl(dest.url);
    const hint =
      stats.value.sizeLevel === 'very-long'
        ? `已複製並開啟 ${dest.name}；若內容過長可改用「匯出 AI 知識檔 (.md)」上傳`
        : `已複製筆記內容並開啟 ${dest.name}，在對話框按 Ctrl+V / Cmd+V 貼上即可提問`;
    uiStore.showToast(hint, 'success');
  } catch (err) {
    uiStore.showToast(
      `已複製內容，但無法開啟 ${dest.name}：${err instanceof Error ? err.message : String(err)}`,
      'error',
    );
  }
}

watch(includeSubNotebooks, () => {
  if (props.scope.kind === 'notebook') {
    void loadNotes();
  }
});

onMounted(() => {
  dialog.value?.showModal();
  void loadNotes();
});

onBeforeUnmount(() => {
  if (copiedTimer) clearTimeout(copiedTimer);
});
</script>

<template>
  <dialog
    ref="dialog"
    aria-labelledby="share-ai-title"
    class="m-auto max-h-[calc(100vh-2rem)] w-[calc(100%-2rem)] max-w-xl overflow-y-auto rounded-2xl border border-[var(--border-subtle)] bg-[var(--surface-elevated)] p-5 text-[var(--ink-primary)] shadow-2xl backdrop:bg-black/35 backdrop:backdrop-blur-[2px]"
    @cancel.prevent="!exporting && emit('close')"
    @keydown.stop
  >
    <!-- Header -->
    <div class="flex items-start justify-between gap-3">
      <div class="min-w-0 space-y-1">
        <div class="flex items-center gap-2">
          <Sparkles class="h-4 w-4 shrink-0 text-[var(--accent)]" aria-hidden="true" />
          <h2 id="share-ai-title" class="text-base font-semibold">給 AI 閱讀</h2>
        </div>
        <p
          class="inline-block max-w-full truncate rounded-md bg-[var(--surface-subtle)] px-2 py-0.5 text-xs text-[var(--ink-secondary)]"
          :title="scopeBadgeLabel"
        >
          {{ scopeBadgeLabel }}
        </p>
      </div>

      <button
        type="button"
        class="rounded-lg p-1 text-[var(--ink-muted)] hover:bg-[var(--surface-hover)] hover:text-[var(--ink-primary)] disabled:opacity-40 cursor-pointer"
        :disabled="exporting"
        aria-label="關閉"
        @click="emit('close')"
      >
        <X class="h-4 w-4" />
      </button>
    </div>

    <!-- Body -->
    <div class="mt-4 space-y-4">
      <div v-if="loading" class="flex items-center justify-center gap-2 py-8 text-xs text-[var(--ink-muted)]">
        <Loader2 class="h-4 w-4 animate-spin text-[var(--accent)]" />
        <span>正在整理筆記內容…</span>
      </div>

      <div
        v-else-if="loadError"
        role="alert"
        class="rounded-xl border border-rose-500/30 bg-rose-500/10 px-3.5 py-3 text-xs text-rose-600 dark:text-rose-400"
      >
        載入筆記失敗：{{ loadError }}
      </div>

      <div
        v-else-if="loadedNotes.length === 0"
        class="rounded-xl border border-[var(--border-subtle)] bg-[var(--surface-subtle)] px-4 py-6 text-center text-xs text-[var(--ink-muted)]"
      >
        這個範圍目前沒有可提供給 AI 閱讀的筆記。
      </div>

      <template v-else>
        <!-- Stats & Size Recommendation -->
        <div class="space-y-2">
          <div class="flex flex-wrap items-center gap-x-2 gap-y-1 text-xs font-medium text-[var(--ink-primary)] tabular-nums">
            <span>共 {{ stats.noteCount }} 篇筆記</span>
            <span class="text-[var(--ink-muted)]">·</span>
            <span>約 {{ stats.charCount.toLocaleString() }} 字</span>
            <span class="text-[var(--ink-muted)]">·</span>
            <span>預估 ~{{ stats.estimatedTokens.toLocaleString() }} tokens</span>
          </div>
          <p class="rounded-xl border px-3 py-2 text-xs leading-relaxed" :class="sizeRecommendation.tone">
            {{ sizeRecommendation.text }}
          </p>
        </div>

        <!-- Compact Options -->
        <div class="space-y-2.5 rounded-xl border border-[var(--border-subtle)] bg-[var(--surface-subtle)] p-3 text-xs">
          <label
            v-if="scope.kind === 'notebook' && descendantCount > 0"
            class="flex cursor-pointer items-center gap-2 text-[var(--ink-primary)]"
          >
            <input
              v-model="includeSubNotebooks"
              type="checkbox"
              class="h-3.5 w-3.5 accent-[var(--accent)]"
            />
            <span>包含子筆記本（額外 {{ descendantCount }} 個子筆記本）</span>
          </label>

          <label
            v-if="loadedNotes.length > 1"
            class="flex cursor-pointer items-center gap-2 text-[var(--ink-primary)]"
          >
            <input
              v-model="includeToc"
              type="checkbox"
              class="h-3.5 w-3.5 accent-[var(--accent)]"
            />
            <span>開頭附上文章目錄</span>
          </label>

          <label class="flex cursor-pointer items-center gap-2 text-[var(--ink-primary)]">
            <input
              v-model="includeMetadata"
              type="checkbox"
              class="h-3.5 w-3.5 accent-[var(--accent)]"
            />
            <span>包含文章資訊（筆記本、標籤、日期與來源）</span>
          </label>

          <div class="space-y-1.5 pt-1 border-t border-[var(--border-subtle)]">
            <div class="text-[11px] font-medium text-[var(--ink-secondary)]">開頭提示詞</div>
            <div class="flex flex-wrap gap-1.5">
              <button
                v-for="preset in AI_PROMPT_PRESETS"
                :key="preset.id"
                type="button"
                class="rounded-lg border px-2.5 py-1 text-[11px] font-medium transition cursor-pointer"
                :class="
                  promptPreset === preset.id
                    ? 'border-[var(--accent)] bg-[var(--accent-soft)] text-[var(--accent)]'
                    : 'border-[var(--border-subtle)] bg-[var(--surface-elevated)] text-[var(--ink-secondary)] hover:bg-[var(--surface-hover)] hover:text-[var(--ink-primary)]'
                "
                @click="promptPreset = preset.id"
              >
                {{ preset.label }}
              </button>
            </div>
          </div>
        </div>

        <!-- Collapsible Preview -->
        <div>
          <button
            type="button"
            class="inline-flex items-center gap-1 text-xs font-medium text-[var(--ink-secondary)] hover:text-[var(--ink-primary)] cursor-pointer"
            @click="showPreview = !showPreview"
          >
            <ChevronUp v-if="showPreview" class="h-3.5 w-3.5" />
            <ChevronDown v-else class="h-3.5 w-3.5" />
            <span>預覽輸出內容</span>
          </button>

          <pre
            v-if="showPreview"
            class="mt-2 max-h-48 overflow-y-auto whitespace-pre-wrap break-words rounded-xl border border-[var(--border-subtle)] bg-[var(--surface-subtle)] p-3 font-mono text-[11px] leading-relaxed text-[var(--ink-secondary)]"
          >{{ previewExcerpt }}</pre>
        </div>

        <!-- Primary Actions -->
        <div class="grid grid-cols-1 sm:grid-cols-2 gap-2">
          <button
            type="button"
            class="inline-flex items-center justify-center gap-1.5 rounded-xl bg-[var(--accent)] hover:bg-[var(--accent-hover)] px-4 py-2 text-xs font-medium text-white transition cursor-pointer"
            @click="copyContentOnly"
          >
            <Check v-if="copiedFeedback" class="h-3.5 w-3.5" />
            <Copy v-else class="h-3.5 w-3.5" />
            <span>{{ copiedFeedback ? '已複製到剪貼簿' : '複製內容' }}</span>
          </button>

          <button
            type="button"
            :disabled="exporting"
            class="inline-flex items-center justify-center gap-1.5 rounded-xl border border-[var(--border-subtle)] bg-[var(--surface-subtle)] hover:bg-[var(--surface-hover)] px-4 py-2 text-xs font-medium text-[var(--ink-primary)] transition disabled:opacity-50 cursor-pointer"
            @click="handleExportMarkdown"
          >
            <Download class="h-3.5 w-3.5 text-[var(--accent)]" />
            <span>{{ exporting ? '匯出中…' : '匯出 AI 知識檔 (.md)' }}</span>
          </button>
        </div>

        <!-- Quick-Launch Bar -->
        <div class="space-y-1.5 border-t border-[var(--border-subtle)] pt-3">
          <div class="text-[11px] font-medium text-[var(--ink-muted)]">
            複製並開啟 AI 網頁（貼上即可提問）
          </div>
          <div class="grid grid-cols-3 gap-2">
            <button
              v-for="dest in AI_DESTINATIONS"
              :key="dest.id"
              type="button"
              class="inline-flex items-center justify-center gap-1.5 rounded-xl border border-[var(--border-subtle)] bg-[var(--surface-elevated)] hover:bg-[var(--surface-hover)] px-3 py-1.5 text-xs font-medium text-[var(--ink-primary)] transition cursor-pointer"
              @click="copyAndOpenAi(dest)"
            >
              <span>{{ dest.name }}</span>
              <ExternalLink class="h-3 w-3 text-[var(--ink-muted)]" />
            </button>
          </div>
        </div>
      </template>
    </div>

    <div class="mt-4 flex justify-end">
      <button
        type="button"
        class="rounded-xl px-3.5 py-1.5 text-xs text-[var(--ink-secondary)] hover:bg-[var(--surface-hover)] disabled:opacity-50 cursor-pointer"
        :disabled="exporting"
        @click="emit('close')"
      >
        關閉
      </button>
    </div>
  </dialog>
</template>
