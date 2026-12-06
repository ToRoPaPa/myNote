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
  shareNotebookAi: [id: string, name: string];
  shareTagAi: [id: string, name: string];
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
  if (s.syncing) {
    return syncStore.progress ? `同步 ${syncStore.progress.percent}%` : '同步中…';
  }
  if (s.lastError) return '同步異常';
  if (s.pendingCount > 0) return `待同步 ${s.pendingCount}`;
  return '已加密同步';
});

const headerStatusBadge = computed(() => {
  if (notesStore.saveState === 'saving') {
    return {
      label: '儲存中…',
      tone: 'bg-[var(--accent-soft)] text-[var(--accent)]',
      title: '正在儲存本機變更',
    };
  }
  if (notesStore.saveState === 'error') {
    return {
      label: '儲存失敗',
      tone: 'bg-rose-500/12 text-rose-600 dark:text-rose-400',
      title: '本機儲存發生錯誤',
    };
  }
  const s = syncStore.status;
  if (!s.configured) {
    return {
      label: '本機最新',
      tone: 'bg-[var(--surface-subtle)] text-[var(--ink-secondary)]',
      title: '目前僅儲存於本機（尚未啟用雲端同步）',
    };
  }
  if (!s.unlocked) {
    return {
      label: '待解鎖',
      tone: 'bg-amber-500/12 text-amber-700 dark:text-amber-300',
      title: '保險庫已上鎖，解鎖後即可同步至最新狀態',
    };
  }
  if (s.syncing) {
    const p = syncStore.progress;
    return {
      label: p ? `同步 ${p.percent}%` : '同步中…',
      tone: 'bg-[var(--accent-soft)] text-[var(--accent)]',
      title: p
        ? `${p.detail ?? '正在與雲端同步最新資料'}（${p.percent}%）`
        : '正在與雲端同步最新資料',
    };
  }
  if (s.lastError) {
    return {
      label: '未同步',
      tone: 'bg-rose-500/12 text-rose-600 dark:text-rose-400',
      title: `上次同步錯誤：${s.lastError}`,
    };
  }
  if (s.pendingCount > 0) {
    return {
      label: `待同步 ${s.pendingCount}`,
      tone: 'bg-amber-500/12 text-amber-700 dark:text-amber-300',
      title: `尚有 ${s.pendingCount} 筆變更待同步至雲端`,
    };
  }
  return {
    label: '最新狀態',
    tone: 'bg-[var(--surface-subtle)] text-[var(--accent-bookmark)]',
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
  <aside class="w-60 shrink-0 h-full flex flex-col border-r border-[var(--border-subtle)] bg-[var(--surface-sidebar)] select-none">
    <!-- Brand & Primary Actions -->
    <div class="p-3 space-y-2.5 border-b border-[var(--border-subtle)]">
      <div class="flex items-center justify-between px-1">
        <div class="flex items-center gap-2">
          <img
            :src="appLogo"
            alt="myNote"
            class="h-6 w-6 rounded-md select-none"
            draggable="false"
          />
          <span class="font-semibold text-[13.5px] tracking-tight text-[var(--ink-primary)]">myNote</span>
        </div>
        <button
          type="button"
          class="text-[10.5px] rounded-full px-2 py-0.5 font-medium transition cursor-pointer"
          :class="headerStatusBadge.tone"
          :title="headerStatusBadge.title"
          @click="syncStore.modalOpen = true"
        >
          {{ headerStatusBadge.label }}
        </button>
      </div>

      <div class="flex items-center gap-1">
        <button
          type="button"
          class="flex-1 inline-flex items-center justify-center gap-1.5 rounded-lg bg-[var(--accent)] hover:bg-[var(--accent-hover)] text-white text-xs font-medium py-1.5 px-3 transition cursor-pointer"
          title="新增筆記 (Ctrl+N)"
          @click="notesStore.createNewNote()"
        >
          <FilePlus2 class="h-3.5 w-3.5" />
          <span>新增筆記</span>
        </button>
        <button
          type="button"
          class="inline-flex items-center justify-center rounded-lg text-[var(--ink-secondary)] hover:bg-[var(--surface-hover)] hover:text-[var(--ink-primary)] p-2 transition cursor-pointer"
          title="從網址擷取網頁 (Ctrl+Shift+L)"
          @click="emit('openWebClipper')"
        >
          <Globe class="h-3.5 w-3.5" />
        </button>
        <button
          type="button"
          class="inline-flex items-center justify-center rounded-lg text-[var(--ink-secondary)] hover:bg-[var(--surface-hover)] hover:text-[var(--ink-primary)] p-2 transition cursor-pointer"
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
          class="w-full flex items-center gap-2.5 rounded-lg px-2.5 py-1.5 text-[13px] transition cursor-pointer"
          :class="
            notesStore.activeView.kind === 'all'
              ? 'bg-[var(--surface-active)] text-[var(--ink-primary)] font-medium'
              : 'text-[var(--ink-secondary)] hover:bg-[var(--surface-hover)] hover:text-[var(--ink-primary)]'
          "
          @click="notesStore.selectView({ kind: 'all' })"
        >
          <FolderOpen
            class="h-4 w-4 transition"
            :class="notesStore.activeView.kind === 'all' ? 'text-[var(--accent)]' : 'text-[var(--ink-muted)]'"
          />
          <span>全部筆記</span>
        </button>

        <button
          type="button"
          class="w-full flex items-center gap-2.5 rounded-lg px-2.5 py-1.5 text-[13px] transition cursor-pointer"
          :class="
            notesStore.activeView.kind === 'pinned'
              ? 'bg-[var(--surface-active)] text-[var(--ink-primary)] font-medium'
              : 'text-[var(--ink-secondary)] hover:bg-[var(--surface-hover)] hover:text-[var(--ink-primary)]'
          "
          @click="notesStore.selectView({ kind: 'pinned' })"
        >
          <Pin
            class="h-4 w-4 transition"
            :class="notesStore.activeView.kind === 'pinned' ? 'text-[var(--accent)]' : 'text-[var(--ink-muted)]'"
          />
          <span>已釘選</span>
        </button>

        <button
          type="button"
          class="w-full flex items-center gap-2.5 rounded-lg px-2.5 py-1.5 text-[13px] transition cursor-pointer"
          :class="
            notesStore.activeView.kind === 'unassigned'
              ? 'bg-[var(--surface-active)] text-[var(--ink-primary)] font-medium'
              : 'text-[var(--ink-secondary)] hover:bg-[var(--surface-hover)] hover:text-[var(--ink-primary)]'
          "
          @click="notesStore.selectView({ kind: 'unassigned' })"
        >
          <Inbox
            class="h-4 w-4 transition"
            :class="notesStore.activeView.kind === 'unassigned' ? 'text-[var(--accent)]' : 'text-[var(--ink-muted)]'"
          />
          <span>未分類</span>
        </button>

        <button
          type="button"
          class="w-full flex items-center gap-2.5 rounded-lg px-2.5 py-1.5 text-[13px] transition cursor-pointer"
          :class="
            notesStore.activeView.kind === 'trash'
              ? 'bg-[var(--surface-active)] text-[var(--ink-primary)] font-medium'
              : 'text-[var(--ink-secondary)] hover:bg-[var(--surface-hover)] hover:text-[var(--ink-primary)]'
          "
          @click="notesStore.selectView({ kind: 'trash' })"
        >
          <Trash2
            class="h-4 w-4 transition"
            :class="notesStore.activeView.kind === 'trash' ? 'text-[var(--accent)]' : 'text-[var(--ink-muted)]'"
          />
          <span>垃圾桶</span>
        </button>
      </nav>

      <!-- Notebooks Section -->
      <div>
        <div class="flex items-center justify-between px-2.5 mb-1">
          <span class="text-xs font-medium text-[var(--ink-muted)]">
            筆記本
          </span>
          <button
            type="button"
            class="rounded p-0.5 text-[var(--ink-muted)] hover:text-[var(--ink-primary)] hover:bg-[var(--surface-hover)] cursor-pointer"
            title="新增筆記本"
            @click="emit('newNotebook', null)"
          >
            <Plus class="h-3.5 w-3.5" />
          </button>
        </div>

        <div v-if="notesStore.notebookTree.length === 0" class="px-2.5 py-1.5 text-xs text-[var(--ink-muted)]">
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
            @share-ai="(id, name) => emit('shareNotebookAi', id, name)"
          />
        </div>
      </div>

      <!-- Tags Section -->
      <div>
        <div class="flex items-center justify-between px-2.5 mb-1">
          <span class="text-xs font-medium text-[var(--ink-muted)]">
            標籤
          </span>
          <button
            type="button"
            class="rounded p-0.5 text-[var(--ink-muted)] hover:text-[var(--ink-primary)] hover:bg-[var(--surface-hover)] cursor-pointer"
            title="新增標籤"
            @click="emit('newTag')"
          >
            <Plus class="h-3.5 w-3.5" />
          </button>
        </div>

        <div v-if="notesStore.tags.length === 0" class="px-2.5 py-1.5 text-xs text-[var(--ink-muted)]">
          尚未建立標籤
        </div>

        <div class="space-y-0.5">
          <div
            v-for="tag in notesStore.tags"
            :key="tag.id"
            class="group flex items-center gap-2 rounded-lg px-2.5 py-1.5 text-[13px] cursor-pointer transition"
            :class="
              notesStore.activeView.kind === 'tag' && notesStore.activeView.id === tag.id
                ? 'bg-[var(--surface-active)] text-[var(--ink-primary)] font-medium'
                : 'text-[var(--ink-secondary)] hover:bg-[var(--surface-hover)] hover:text-[var(--ink-primary)]'
            "
            @click="notesStore.selectView({ kind: 'tag', id: tag.id })"
          >
            <Hash
              class="h-3.5 w-3.5 shrink-0 transition"
              :class="
                notesStore.activeView.kind === 'tag' && notesStore.activeView.id === tag.id
                  ? 'text-[var(--accent)]'
                  : 'text-[var(--ink-muted)]'
              "
            />
            <span class="flex-1 truncate">{{ tag.name }}</span>
            <span class="text-[11px] text-[var(--ink-muted)] tabular-nums group-hover:hidden">
              {{ tag.noteCount ?? 0 }}
            </span>
            <div class="hidden group-hover:flex items-center gap-0.5 shrink-0">
              <button
                type="button"
                class="rounded p-0.5 text-[var(--ink-muted)] hover:text-[var(--accent)] cursor-pointer"
                title="給 AI 閱讀此標籤文章"
                @click.stop="emit('shareTagAi', tag.id, tag.name)"
              >
                <Sparkles class="h-3 w-3" />
              </button>
              <button
                type="button"
                class="rounded p-0.5 text-[var(--ink-muted)] hover:text-rose-500 cursor-pointer"
                title="刪除標籤"
                @click.stop="emit('deleteTag', tag.id, tag.name)"
              >
                <Trash2 class="h-3 w-3" />
              </button>
            </div>
          </div>
        </div>
      </div>
    </div>

    <!-- Footer Status & Icon Rail -->
    <footer class="border-t border-[var(--border-subtle)] px-2.5 py-2 flex items-center justify-between gap-1 text-xs text-[var(--ink-secondary)]">
      <button
        type="button"
        class="inline-flex items-center gap-1.5 rounded-lg px-1.5 py-1 hover:bg-[var(--surface-hover)] hover:text-[var(--ink-primary)] transition cursor-pointer min-w-0 truncate"
        :title="
          syncStore.status.configured
            ? `雲端同步設定（${syncStore.status.provider === 'google_drive' ? 'Google Drive' : 'Cloudflare'}）`
            : '開啟雲端同步設定'
        "
        @click="syncStore.modalOpen = true"
      >
        <CloudOff v-if="!syncStore.status.configured" class="h-3.5 w-3.5 shrink-0 text-[var(--ink-muted)]" />
        <Lock v-else-if="!syncStore.status.unlocked" class="h-3.5 w-3.5 shrink-0 text-amber-500" />
        <CloudAlert v-else-if="syncStore.status.lastError" class="h-3.5 w-3.5 shrink-0 text-rose-500" />
        <Cloud v-else class="h-3.5 w-3.5 shrink-0 text-[var(--accent-bookmark)]" />
        <span class="truncate">{{ syncBadgeLabel }}</span>
      </button>

      <div class="flex items-center gap-0.5 shrink-0">
        <button
          v-if="syncStore.status.configured && syncStore.status.unlocked"
          type="button"
          class="rounded-lg p-1.5 text-[var(--ink-muted)] hover:text-[var(--ink-primary)] hover:bg-[var(--surface-hover)] transition cursor-pointer"
          :title="
            syncStore.status.syncing && syncStore.progress
              ? `同步中 ${syncStore.progress.percent}%${syncStore.progress.detail ? ' · ' + syncStore.progress.detail : ''}`
              : '立即同步'
          "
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
            :class="{ 'animate-spin text-[var(--accent)]': syncStore.status.syncing }"
          />
        </button>

        <button
          type="button"
          class="rounded-lg p-1.5 text-[var(--ink-muted)] hover:text-[var(--ink-primary)] hover:bg-[var(--surface-hover)] transition cursor-pointer"
          title="清理未使用的本機附件"
          @click="handleCleanupOrphans"
        >
          <Sparkles class="h-3.5 w-3.5" />
        </button>

        <button
          type="button"
          class="rounded-lg p-1.5 text-[var(--ink-muted)] hover:text-[var(--ink-primary)] hover:bg-[var(--surface-hover)] transition cursor-pointer"
          :title="`切換外觀主題（目前：${themeLabel}）`"
          @click="uiStore.cycleTheme()"
        >
          <Sun v-if="uiStore.theme === 'light'" class="h-3.5 w-3.5" />
          <Moon v-else-if="uiStore.theme === 'dark'" class="h-3.5 w-3.5" />
          <Monitor v-else class="h-3.5 w-3.5" />
        </button>

        <button
          type="button"
          class="rounded-lg p-1.5 text-[var(--ink-muted)] hover:text-[var(--ink-primary)] hover:bg-[var(--surface-hover)] transition cursor-pointer"
          title="應用程式設定與安全鎖"
          @click="uiStore.settingsModalOpen = true"
        >
          <Settings class="h-3.5 w-3.5" />
        </button>
      </div>
    </footer>
  </aside>
</template>
