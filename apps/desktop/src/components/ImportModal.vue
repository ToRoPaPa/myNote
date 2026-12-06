<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref, watch } from 'vue';
import { listen, type UnlistenFn } from '@tauri-apps/api/event';
import {
  Archive,
  ChevronDown,
  ChevronUp,
  FolderOpen,
  Link2,
  Loader2,
  RefreshCw,
  Upload,
  X,
} from 'lucide-vue-next';
import type { DetectedUpnoteBackup, ImportProgressEvent } from '@mynote/shared';
import * as api from '@/api/tauri';
import { useNotesStore, type ImportSummary } from '@/stores/notes';
import { useUiStore } from '@/stores/ui';
import {
  formatErrorMessage,
  formatFileSizeZh,
  formatRelativeTimeZh,
} from '@/utils/content';

const props = defineProps<{
  open: boolean;
}>();

const emit = defineEmits<{
  close: [];
}>();

const notesStore = useNotesStore();
const uiStore = useUiStore();

const scanning = ref(false);
const busy = ref(false);
const errorMsg = ref<string | null>(null);
const detectedBackups = ref<DetectedUpnoteBackup[]>([]);
const showOlderBackups = ref(false);
const manualPath = ref('');
const extractPdfText = ref(false);
const progress = ref<ImportProgressEvent | null>(null);
let unlistenProgress: UnlistenFn | null = null;

onMounted(async () => {
  try {
    unlistenProgress = await listen<ImportProgressEvent>('import-progress', (evt) => {
      progress.value = evt.payload;
    });
  } catch {
    // Ignore outside Tauri runtime
  }
});

onBeforeUnmount(() => {
  unlistenProgress?.();
  unlistenProgress = null;
});

const latestBackup = computed(() => detectedBackups.value[0] ?? null);
const olderBackups = computed(() => detectedBackups.value.slice(1));

async function scanBackups() {
  scanning.value = true;
  errorMsg.value = null;
  try {
    detectedBackups.value = await api.detectUpnoteBackups();
  } catch (err) {
    errorMsg.value = formatErrorMessage(err);
  } finally {
    scanning.value = false;
  }
}

watch(
  () => props.open,
  (isOpen) => {
    if (isOpen) {
      errorMsg.value = null;
      manualPath.value = '';
      extractPdfText.value = false;
      showOlderBackups.value = false;
      void scanBackups();
    }
  },
);

function notifyAndClose(res: ImportSummary) {
  const skipped = res.skippedDuplicates ?? 0;
  if (res.notesImported > 0 || res.notebooksImported > 0) {
    const details: string[] = [];
    if (res.notebooksImported > 0) details.push(`${res.notebooksImported} 個筆記本`);
    if (res.notesImported > 0) details.push(`${res.notesImported} 篇筆記`);
    if (res.attachmentsImported > 0) details.push(`${res.attachmentsImported} 個附件`);
    if (skipped > 0) details.push(`略過 ${skipped} 篇重複`);
    uiStore.showToast(`已成功匯入 ${details.join('、')}`, 'success', 4800);
  } else if (skipped > 0) {
    uiStore.showToast(`所有筆記皆已存在，已略過 ${skipped} 篇重複筆記`, 'info', 4000);
  } else {
    uiStore.showToast('未發現可匯入的筆記內容');
  }
  emit('close');
}

async function handleImportPath(filePath: string) {
  const clean = filePath.trim();
  if (!clean || busy.value) return;
  busy.value = true;
  errorMsg.value = null;
  progress.value = null;
  try {
    const res = await notesStore.importFromPaths([clean], extractPdfText.value);
    notifyAndClose(res);
  } catch (err) {
    errorMsg.value = formatErrorMessage(err);
  } finally {
    busy.value = false;
    progress.value = null;
  }
}

async function handleBrowseFiles() {
  if (busy.value) return;
  busy.value = true;
  errorMsg.value = null;
  progress.value = null;
  try {
    const res = await notesStore.importFilesToNotes(extractPdfText.value);
    if (
      res.notesImported > 0 ||
      res.notebooksImported > 0 ||
      (res.skippedDuplicates ?? 0) > 0
    ) {
      notifyAndClose(res);
    }
  } catch (err) {
    errorMsg.value = formatErrorMessage(err);
  } finally {
    busy.value = false;
    progress.value = null;
  }
}
</script>

<template>
  <Teleport to="body">
    <div
      v-if="props.open"
      class="fixed inset-0 z-50 flex items-center justify-center bg-black/35 backdrop-blur-[2px] p-4"
      @mousedown.self="!busy && emit('close')"
    >
      <div class="w-full max-w-lg rounded-2xl border border-[var(--border-subtle)] bg-[var(--surface-elevated)] shadow-2xl p-5 space-y-4">
        <header class="flex items-start justify-between gap-2">
          <div class="flex items-center gap-2.5">
            <div class="flex h-8 w-8 items-center justify-center rounded-xl bg-[var(--accent-soft)] text-[var(--accent)]">
              <Upload class="h-4 w-4" />
            </div>
            <div>
              <h3 class="text-sm font-semibold text-[var(--ink-primary)]">匯入筆記與備份</h3>
              <p class="text-[11px] text-[var(--ink-muted)]">
                支援 UpNote (.upnx)、Markdown (YAML 日期/標籤)、HTML、Evernote (.enex)、PDF (.pdf)
              </p>
            </div>
          </div>
          <button
            type="button"
            :disabled="busy"
            class="rounded-lg p-1 text-[var(--ink-muted)] hover:text-[var(--ink-primary)] hover:bg-[var(--surface-hover)] disabled:opacity-40 transition cursor-pointer"
            @click="emit('close')"
          >
            <X class="h-4 w-4" />
          </button>
        </header>

        <label class="flex items-center gap-2 text-xs text-[var(--ink-secondary)]">
          <input v-model="extractPdfText" type="checkbox" :disabled="busy" />
          將 PDF 轉成可編輯文字（仍保留原檔）
        </label>

        <!-- Section 1: Auto-detected UpNote Backups -->
        <section class="rounded-xl border border-[var(--border-subtle)] bg-[var(--surface-list)] p-3.5 space-y-2.5">
          <div class="flex items-center justify-between">
            <div class="flex items-center gap-1.5 text-xs font-medium text-[var(--ink-primary)]">
              <Archive class="h-3.5 w-3.5 text-[var(--accent)]" />
              <span>自動偵測本機 UpNote 備份 (.upnx)</span>
            </div>
            <button
              type="button"
              :disabled="scanning || busy"
              class="inline-flex items-center gap-1 text-[11px] text-[var(--ink-muted)] hover:text-[var(--accent)] disabled:opacity-40 transition cursor-pointer"
              @click="scanBackups"
            >
              <RefreshCw class="h-3 w-3" :class="{ 'animate-spin': scanning }" />
              <span>重新掃描</span>
            </button>
          </div>

          <div v-if="latestBackup" class="space-y-2">
            <div class="rounded-xl border border-[var(--border-subtle)] bg-[var(--surface-elevated)] p-3 space-y-2">
              <div class="flex items-start justify-between gap-2">
                <div class="min-w-0 space-y-0.5">
                  <div class="flex items-center gap-1.5">
                    <span class="inline-flex items-center rounded-full bg-emerald-500/12 text-emerald-600 dark:text-emerald-400 px-2 py-0.5 text-[10px] font-medium">
                      最新快照
                    </span>
                    <span class="text-xs font-medium truncate text-[var(--ink-primary)]">
                      {{ latestBackup.filename }}
                    </span>
                  </div>
                  <div class="text-[11px] text-[var(--ink-muted)]">
                    {{ formatRelativeTimeZh(latestBackup.modifiedAt) }} ·
                    {{ formatFileSizeZh(latestBackup.sizeBytes) }}
                  </div>
                </div>
                <button
                  type="button"
                  :disabled="busy"
                  class="shrink-0 inline-flex items-center gap-1 rounded-xl bg-[var(--accent)] hover:bg-[var(--accent-hover)] text-white px-3 py-1.5 text-xs font-medium transition disabled:opacity-50 cursor-pointer"
                  @click="handleImportPath(latestBackup.filePath)"
                >
                  <span>一鍵匯入最新備份</span>
                </button>
              </div>
              <div
                class="text-[10px] font-mono text-[var(--ink-muted)] truncate select-all"
                :title="latestBackup.filePath"
              >
                {{ latestBackup.filePath }}
              </div>
            </div>

            <div v-if="olderBackups.length > 0" class="space-y-1.5">
              <button
                type="button"
                class="inline-flex items-center gap-1 text-[11px] text-[var(--ink-muted)] hover:text-[var(--ink-primary)] cursor-pointer"
                @click="showOlderBackups = !showOlderBackups"
              >
                <ChevronUp v-if="showOlderBackups" class="h-3.5 w-3.5" />
                <ChevronDown v-else class="h-3.5 w-3.5" />
                <span>顯示其他 {{ olderBackups.length }} 個較舊備份快照</span>
              </button>

              <div
                v-if="showOlderBackups"
                class="max-h-40 overflow-y-auto space-y-1 rounded-lg border border-[var(--border-subtle)] bg-[var(--surface-elevated)] p-1.5"
              >
                <div
                  v-for="item in olderBackups"
                  :key="item.filePath"
                  class="flex items-center justify-between gap-2 rounded-lg px-2.5 py-1.5 hover:bg-[var(--surface-hover)] text-xs"
                >
                  <div class="min-w-0">
                    <div class="font-medium truncate text-[var(--ink-primary)]">{{ item.filename }}</div>
                    <div class="text-[10px] text-[var(--ink-muted)]">
                      {{ formatRelativeTimeZh(item.modifiedAt) }} ·
                      {{ formatFileSizeZh(item.sizeBytes) }}
                    </div>
                  </div>
                  <button
                    type="button"
                    :disabled="busy"
                    class="shrink-0 rounded-lg border border-[var(--border-subtle)] px-2.5 py-1 text-[11px] font-medium text-[var(--ink-secondary)] hover:bg-[var(--surface-hover)] disabled:opacity-40 cursor-pointer"
                    @click="handleImportPath(item.filePath)"
                  >
                    匯入
                  </button>
                </div>
              </div>
            </div>
          </div>

          <p v-else class="text-xs text-[var(--ink-muted)]">
            {{
              scanning
                ? '正在掃描本機 UpNote 備份資料夾…'
                : '未在預設設定資料夾偵測到 UpNote 備份，可使用下方路徑匯入或手動選檔。'
            }}
          </p>
        </section>

        <!-- Section 2: Paste File Path Directly -->
        <form class="space-y-1.5" @submit.prevent="handleImportPath(manualPath)">
          <label class="flex items-center gap-1.5 text-xs font-medium text-[var(--ink-secondary)]">
            <Link2 class="h-3.5 w-3.5 text-[var(--ink-muted)]" />
            <span>直接貼上檔案完整路徑</span>
          </label>
          <div class="flex gap-2">
            <input
              v-model="manualPath"
              type="text"
              :disabled="busy"
              placeholder="貼上 .upnx / .md / .enex / .html / .pdf / 圖片完整路徑…"
              class="flex-1 rounded-xl border border-[var(--border-subtle)] bg-[var(--surface-subtle)] px-3 py-2 text-xs font-mono text-[var(--ink-primary)] placeholder:text-[var(--ink-muted)] focus:outline-none focus:border-[var(--accent)] disabled:opacity-50"
            />
            <button
              type="submit"
              :disabled="busy || !manualPath.trim()"
              class="shrink-0 rounded-xl border border-[var(--border-subtle)] px-3 py-2 text-xs font-medium text-[var(--ink-secondary)] hover:bg-[var(--surface-hover)] hover:text-[var(--ink-primary)] disabled:opacity-40 transition cursor-pointer"
            >
              匯入路徑
            </button>
          </div>
        </form>

        <!-- Section 3: Standard File Picker -->
        <div class="space-y-1.5 pt-0.5">
          <button
            type="button"
            :disabled="busy"
            class="w-full inline-flex items-center justify-center gap-1.5 rounded-xl border border-[var(--border-subtle)] bg-[var(--surface-subtle)] hover:bg-[var(--surface-hover)] text-[var(--ink-primary)] py-2.5 text-xs font-medium transition disabled:opacity-50 cursor-pointer"
            @click="handleBrowseFiles"
          >
            <FolderOpen class="h-3.5 w-3.5 text-[var(--ink-muted)]" />
            <span>開啟檔案視窗挑選檔案…</span>
          </button>
          <p class="text-[11px] text-[var(--ink-muted)] text-center">
            提示：在 Linux 檔案視窗中按 <kbd class="rounded border border-[var(--border-subtle)] px-1 py-0.2 font-mono text-[10px]">Ctrl+H</kbd> 可顯示 <code class="font-mono">.config</code> 等隱藏資料夾
          </p>
        </div>

        <div
          v-if="busy"
          class="space-y-2 rounded-xl bg-[var(--accent-soft)] border border-[var(--border-subtle)] px-3 py-2.5 text-xs text-[var(--accent)]"
        >
          <div class="flex items-center gap-2">
            <Loader2 class="h-4 w-4 animate-spin shrink-0" />
            <span v-if="progress" class="truncate">
              正在匯入「{{ progress.filename }}」：已寫入 {{ progress.notesImported }} 篇筆記<template v-if="progress.attachmentsImported > 0">、{{ progress.attachmentsImported }} 個附件</template>（{{ progress.percent }}%）
            </span>
            <span v-else>
              正在解析並寫入筆記與附件，檔案較大時可能需要數秒，請稍候…
            </span>
          </div>
          <div
            v-if="progress"
            class="h-1.5 w-full overflow-hidden rounded-full bg-[var(--border-subtle)]"
          >
            <div
              class="h-full bg-[var(--accent)] transition-all duration-150"
              :style="{ width: `${progress.percent}%` }"
            />
          </div>
        </div>

        <div
          v-if="errorMsg"
          class="rounded-xl bg-rose-500/10 border border-rose-500/25 px-3 py-2 text-xs text-rose-600 dark:text-rose-300"
        >
          匯入失敗：{{ errorMsg }}
        </div>
      </div>
    </div>
  </Teleport>
</template>
