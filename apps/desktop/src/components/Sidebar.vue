<script setup lang="ts">
import { computed } from 'vue';
import {
  Cloud,
  CloudAlert,
  CloudOff,
  FilePlus2,
  FolderOpen,
  Globe,
  Hash,
  Inbox,
  Lock,
  Monitor,
  Moon,
  Pin,
  Plus,
  RefreshCw,
  Settings,
  Sparkles,
  Sun,
  Trash2,
  Upload,
} from 'lucide-vue-next';
import appLogo from '@/assets/app-logo.png';
import { useNotesStore } from '@/stores/notes';
import { useSyncStore } from '@/stores/sync';
import { useUiStore } from '@/stores/ui';
import { formatFileSizeZh } from '@/utils/content';
import NotebookTreeItem from './NotebookTreeItem.vue';

const emit = defineEmits<{
  newNotebook: [parentId: string | null];
  renameNotebook: [id: string, name: string];
  deleteNotebook: [id: string, name: string];
  newTag: [];
  deleteTag: [id: string, name: string];
  openWebClipper: [];
  openImport: [];
}>();

const notesStore = useNotesStore();
const syncStore = useSyncStore();
const uiStore = useUiStore();

const syncBadgeLabel = computed(() => {
  const s = syncStore.status;
  if (!s.configured) return '設定雲端';
  if (!s.unlocked) return '保險庫上鎖';
  if (s.syncing) return '同步中…';
  if (s.lastError) return '同步異常';
  if (s.pendingCount > 0) return `待同步 ${s.pendingCount}`;
  return '已加密同步';
});

const headerStatusBadge = computed(() => {
  if (notesStore.saveState === 'saving') {
    return {
      label: '儲存中…',
      tone: 'bg-indigo-500/10 text-indigo-600 dark:text-indigo-400',
      title: '正在儲存本機變更',
    };
  }
  if (notesStore.saveState === 'error') {
    return {
      label: '儲存失敗',
      tone: 'bg-rose-500/10 text-rose-600 dark:text-rose-400',
      title: '本機儲存發生錯誤',
    };
  }
  const s = syncStore.status;
  if (!s.configured) {
    return {
      label: '本機最新',
      tone: 'bg-neutral-500/10 text-neutral-600 dark:text-neutral-300',
      title: '目前僅儲存於本機（尚未啟用雲端同步）',
    };
  }
  if (!s.unlocked) {
    return {
      label: '待解鎖',
      tone: 'bg-amber-500/10 text-amber-600 dark:text-amber-400',
      title: '保險庫已上鎖，解鎖後即可同步至最新狀態',
    };
  }
  if (s.syncing) {
    return {
      label: '同步中…',
      tone: 'bg-indigo-500/10 text-indigo-600 dark:text-indigo-400',
      title: '正在與雲端同步最新資料',
    };
  }
  if (s.lastError) {
    return {
      label: '未同步',
      tone: 'bg-rose-500/10 text-rose-600 dark:text-rose-400',
      title: `上次同步錯誤：${s.lastError}`,
    };
  }
  if (s.pendingCount > 0) {
    return {
      label: '有待同步',
      tone: 'bg-amber-500/10 text-amber-600 dark:text-amber-400',
      title: `尚有 ${s.pendingCount} 筆變更待同步至雲端`,
    };
  }
  return {
    label: '最新狀態',
    tone: 'bg-emerald-500/10 text-emerald-600 dark:text-emerald-400',
    title: '本機與雲端皆為最新狀態',
  };
});

const selectedNotebookId = computed(() =>
  notesStore.activeView.kind === 'notebook' ? notesStore.activeView.id : null,
);

const themeLabel = computed(() => {
  if (uiStore.theme === 'light') return '淺色主題';
  if (uiStore.theme === 'dark') return '深色主題';
  return '跟隨系統';
});

async function handleCleanupOrphans() {
  try {
    const report = await notesStore.runOrphanAttachmentCleanup();
    if (report.removedFiles === 0) {
      uiStore.showToast('目前沒有孤立的本機附件檔案');
    } else {
      uiStore.showToast(
        `已清理 ${report.removedFiles} 個未使用附件（釋放 ${formatFileSizeZh(report.freedBytes)}）`,
        'success',
      );
    }
  } catch (err) {
    uiStore.showToast(
      `清理失敗：${err instanceof Error ? err.message : String(err)}`,
      'error',
    );
  }
}
</script>

<template>
  <aside class="w-60 shrink-0 h-full flex flex-col border-r border-neutral-200 dark:border-neutral-800 bg-neutral-100/70 dark:bg-neutral-900/80 select-none">
    <!-- Brand & Primary Actions -->
    <div class="p-3 space-y-2.5 border-b border-neutral-200/80 dark:border-neutral-800">
      <div class="flex items-center justify-between px-1">
        <div class="flex items-center gap-2">
          <img
            :src="appLogo"
            alt="myNote"
            class="h-7 w-7 rounded-lg shadow-xs select-none"
            draggable="false"
          />
          <span class="font-semibold text-sm tracking-tight">myNote</span>
        </div>
        <button
          type="button"
          class="text-[10px] rounded-full px-2 py-0.5 font-medium transition cursor-pointer"
          :class="headerStatusBadge.tone"
          :title="headerStatusBadge.title"
          @click="syncStore.modalOpen = true"
        >
          {{ headerStatusBadge.label }}
        </button>
      </div>

      <div class="flex gap-1.5">
        <button
          type="button"
          class="flex-1 inline-flex items-center justify-center gap-1.5 rounded-xl bg-indigo-600 hover:bg-indigo-700 text-white text-xs font-medium py-2 px-3 shadow-xs transition cursor-pointer"
          title="新增筆記 (Ctrl+N)"
          @click="notesStore.createNewNote()"
        >
          <FilePlus2 class="h-3.5 w-3.5" />
          <span>新增筆記</span>
        </button>
        <button
          type="button"
          class="inline-flex items-center justify-center rounded-xl border border-neutral-300 dark:border-neutral-700 bg-white dark:bg-neutral-800 hover:bg-neutral-50 dark:hover:bg-neutral-700 text-neutral-700 dark:text-neutral-200 px-2.5 py-2 transition cursor-pointer"
          title="從網址擷取網頁 (Ctrl+Shift+L)"
          @click="emit('openWebClipper')"
        >
          <Globe class="h-3.5 w-3.5" />
        </button>
        <button
          type="button"
          class="inline-flex items-center justify-center rounded-xl border border-neutral-300 dark:border-neutral-700 bg-white dark:bg-neutral-800 hover:bg-neutral-50 dark:hover:bg-neutral-700 text-neutral-700 dark:text-neutral-200 px-2.5 py-2 transition cursor-pointer"
          title="匯入筆記與備份（UpNote .upnx / Markdown / HTML / .enex）"
          @click="emit('openImport')"
        >
          <Upload class="h-3.5 w-3.5" />
        </button>
      </div>
    </div>

    <!-- Navigation Scroll Area -->
    <div class="flex-1 min-h-0 overflow-y-auto p-2 space-y-5">
      <!-- Quick Filters -->
      <nav class="space-y-0.5">
        <button
          type="button"
          class="w-full flex items-center gap-2.5 rounded-lg px-2.5 py-1.5 text-sm transition cursor-pointer"
          :class="
            notesStore.activeView.kind === 'all'
              ? 'bg-indigo-50 dark:bg-indigo-950/60 text-indigo-700 dark:text-indigo-300 font-medium'
              : 'text-neutral-700 dark:text-neutral-300 hover:bg-neutral-200/60 dark:hover:bg-neutral-800/70'
          "
          @click="notesStore.selectView({ kind: 'all' })"
        >
          <FolderOpen class="h-4 w-4 text-indigo-500" />
          <span>全部筆記</span>
        </button>

        <button
          type="button"
          class="w-full flex items-center gap-2.5 rounded-lg px-2.5 py-1.5 text-sm transition cursor-pointer"
          :class="
            notesStore.activeView.kind === 'pinned'
              ? 'bg-indigo-50 dark:bg-indigo-950/60 text-indigo-700 dark:text-indigo-300 font-medium'
              : 'text-neutral-700 dark:text-neutral-300 hover:bg-neutral-200/60 dark:hover:bg-neutral-800/70'
          "
          @click="notesStore.selectView({ kind: 'pinned' })"
        >
          <Pin class="h-4 w-4 text-amber-500" />
          <span>已釘選</span>
        </button>

        <button
          type="button"
          class="w-full flex items-center gap-2.5 rounded-lg px-2.5 py-1.5 text-sm transition cursor-pointer"
          :class="
            notesStore.activeView.kind === 'unassigned'
              ? 'bg-indigo-50 dark:bg-indigo-950/60 text-indigo-700 dark:text-indigo-300 font-medium'
              : 'text-neutral-700 dark:text-neutral-300 hover:bg-neutral-200/60 dark:hover:bg-neutral-800/70'
          "
          @click="notesStore.selectView({ kind: 'unassigned' })"
        >
          <Inbox class="h-4 w-4 text-sky-500" />
          <span>未分類</span>
        </button>

        <button
          type="button"
          class="w-full flex items-center gap-2.5 rounded-lg px-2.5 py-1.5 text-sm transition cursor-pointer"
          :class="
            notesStore.activeView.kind === 'trash'
              ? 'bg-rose-50 dark:bg-rose-950/40 text-rose-700 dark:text-rose-300 font-medium'
              : 'text-neutral-700 dark:text-neutral-300 hover:bg-neutral-200/60 dark:hover:bg-neutral-800/70'
          "
          @click="notesStore.selectView({ kind: 'trash' })"
        >
          <Trash2 class="h-4 w-4 text-neutral-400" />
          <span>垃圾桶</span>
        </button>
      </nav>

      <!-- Notebooks Section -->
      <div>
        <div class="flex items-center justify-between px-2.5 mb-1">
          <span class="text-[11px] font-semibold uppercase tracking-wider text-neutral-500">
            筆記本
          </span>
          <button
            type="button"
            class="rounded p-0.5 text-neutral-400 hover:text-indigo-600 dark:hover:text-indigo-400 hover:bg-neutral-200/60 dark:hover:bg-neutral-800"
            title="新增筆記本"
            @click="emit('newNotebook', null)"
          >
            <Plus class="h-3.5 w-3.5" />
          </button>
        </div>

        <div v-if="notesStore.notebookTree.length === 0" class="px-2.5 py-1.5 text-xs text-neutral-400">
          尚未建立筆記本
        </div>

        <div class="space-y-0.5">
          <NotebookTreeItem
            v-for="node in notesStore.notebookTree"
            :key="node.notebook.id"
            :node="node"
            :depth="0"
            :selected-id="selectedNotebookId"
            @select="notesStore.selectView({ kind: 'notebook', id: $event })"
            @create-child="emit('newNotebook', $event)"
            @rename="(id, name) => emit('renameNotebook', id, name)"
            @remove="(id, name) => emit('deleteNotebook', id, name)"
          />
        </div>
      </div>

      <!-- Tags Section -->
      <div>
        <div class="flex items-center justify-between px-2.5 mb-1">
          <span class="text-[11px] font-semibold uppercase tracking-wider text-neutral-500">
            標籤
          </span>
          <button
            type="button"
            class="rounded p-0.5 text-neutral-400 hover:text-indigo-600 dark:hover:text-indigo-400 hover:bg-neutral-200/60 dark:hover:bg-neutral-800"
            title="新增標籤"
            @click="emit('newTag')"
          >
            <Plus class="h-3.5 w-3.5" />
          </button>
        </div>

        <div v-if="notesStore.tags.length === 0" class="px-2.5 py-1.5 text-xs text-neutral-400">
          尚未建立標籤
        </div>

        <div class="space-y-0.5">
          <div
            v-for="tag in notesStore.tags"
            :key="tag.id"
            class="group flex items-center gap-2 rounded-lg px-2.5 py-1.5 text-sm cursor-pointer transition"
            :class="
              notesStore.activeView.kind === 'tag' && notesStore.activeView.id === tag.id
                ? 'bg-indigo-50 dark:bg-indigo-950/60 text-indigo-700 dark:text-indigo-300 font-medium'
                : 'text-neutral-700 dark:text-neutral-300 hover:bg-neutral-200/60 dark:hover:bg-neutral-800/70'
            "
            @click="notesStore.selectView({ kind: 'tag', id: tag.id })"
          >
            <Hash class="h-3.5 w-3.5 shrink-0 text-neutral-400" />
            <span class="flex-1 truncate">{{ tag.name }}</span>
            <span class="text-[11px] text-neutral-400 tabular-nums">
              {{ tag.noteCount ?? 0 }}
            </span>
            <button
              type="button"
              class="hidden group-hover:inline-flex rounded p-0.5 text-neutral-400 hover:text-rose-600"
              title="刪除標籤"
              @click.stop="emit('deleteTag', tag.id, tag.name)"
            >
              <Trash2 class="h-3 w-3" />
            </button>
          </div>
        </div>
      </div>
    </div>

    <!-- Footer Status & Theme Switcher -->
    <footer class="border-t border-neutral-200 dark:border-neutral-800 px-2 py-2 flex items-center justify-between gap-1 text-xs text-neutral-500">
      <div class="flex items-center gap-0.5 min-w-0">
        <button
          type="button"
          class="inline-flex items-center gap-1 rounded-lg px-1.5 py-1 hover:bg-neutral-200/70 dark:hover:bg-neutral-800 transition cursor-pointer truncate"
          title="開啟 Cloudflare E2EE 雲端同步設定"
          @click="syncStore.modalOpen = true"
        >
          <CloudOff v-if="!syncStore.status.configured" class="h-3.5 w-3.5 shrink-0 text-neutral-400" />
          <Lock v-else-if="!syncStore.status.unlocked" class="h-3.5 w-3.5 shrink-0 text-amber-500" />
          <CloudAlert v-else-if="syncStore.status.lastError" class="h-3.5 w-3.5 shrink-0 text-rose-500" />
          <Cloud v-else class="h-3.5 w-3.5 shrink-0 text-emerald-500" />
          <span class="truncate">{{ syncBadgeLabel }}</span>
        </button>

        <button
          v-if="syncStore.status.configured && syncStore.status.unlocked"
          type="button"
          class="rounded p-1 text-neutral-400 hover:text-indigo-600 dark:hover:text-indigo-400 hover:bg-neutral-200/70 dark:hover:bg-neutral-800 transition cursor-pointer"
          title="立即同步"
          @click="
            syncStore
              .syncNow()
              .catch((e) =>
                uiStore.showToast(e instanceof Error ? e.message : String(e), 'error'),
              )
          "
        >
          <RefreshCw
            class="h-3.5 w-3.5"
            :class="{ 'animate-spin text-indigo-500': syncStore.status.syncing }"
          />
        </button>

        <button
          type="button"
          class="rounded p-1 text-neutral-400 hover:text-indigo-600 dark:hover:text-indigo-400 hover:bg-neutral-200/70 dark:hover:bg-neutral-800 transition cursor-pointer"
          title="清理未使用的本機附件"
          @click="handleCleanupOrphans"
        >
          <Sparkles class="h-3.5 w-3.5" />
        </button>

        <button
          type="button"
          class="rounded p-1 text-neutral-400 hover:text-indigo-600 dark:hover:text-indigo-400 hover:bg-neutral-200/70 dark:hover:bg-neutral-800 transition cursor-pointer"
          title="應用程式設定與安全鎖"
          @click="uiStore.settingsModalOpen = true"
        >
          <Settings class="h-3.5 w-3.5" />
        </button>
      </div>
      <button
        type="button"
        class="inline-flex items-center gap-1 rounded-lg px-2 py-1 hover:bg-neutral-200/70 dark:hover:bg-neutral-800 text-neutral-600 dark:text-neutral-300 transition cursor-pointer"
        :title="`切換主題（目前：${themeLabel}）`"
        @click="uiStore.cycleTheme()"
      >
        <Sun v-if="uiStore.theme === 'light'" class="h-3.5 w-3.5" />
        <Moon v-else-if="uiStore.theme === 'dark'" class="h-3.5 w-3.5" />
        <Monitor v-else class="h-3.5 w-3.5" />
        <span>{{ themeLabel }}</span>
      </button>
    </footer>
  </aside>
</template>
