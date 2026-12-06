<script setup lang="ts">
import { onBeforeUnmount, onMounted, ref } from 'vue';
import { listen, type UnlistenFn } from '@tauri-apps/api/event';
import { ArrowDownToLine, ExternalLink, Loader2, Sparkles, X } from 'lucide-vue-next';
import { useNotesStore } from '@/stores/notes';
import { useSyncStore } from '@/stores/sync';
import { useUiStore } from '@/stores/ui';
import { useUpdaterStore } from '@/stores/updater';
import Sidebar from '@/components/Sidebar.vue';
import NoteList from '@/components/NoteList.vue';
import EditorPane from '@/components/EditorPane.vue';
import InputModal, { type ModalConfig } from '@/components/InputModal.vue';
import ImportModal from '@/components/ImportModal.vue';
import WebClipperModal from '@/components/WebClipperModal.vue';
import SyncSettingsModal from '@/components/SyncSettingsModal.vue';
import AppSettingsModal from '@/components/AppSettingsModal.vue';
import AppLockOverlay from '@/components/AppLockOverlay.vue';
import ShareForAiModal from '@/components/ShareForAiModal.vue';
import type { AiShareScope } from '@/utils/aiExport';
import type { ClipMode } from '@/utils/webclipper';

const notesStore = useNotesStore();
const syncStore = useSyncStore();
const uiStore = useUiStore();
const updaterStore = useUpdaterStore();

const noteListRef = ref<InstanceType<typeof NoteList> | null>(null);
const editorPaneRef = ref<InstanceType<typeof EditorPane> | null>(null);

const clipperOpen = ref(false);
const clipperBusy = ref(false);
const clipperError = ref<string | null>(null);
const importModalOpen = ref(false);
const aiShareScope = ref<AiShareScope | null>(null);

const modalOpen = ref(false);
const modalConfig = ref<ModalConfig | null>(null);
let modalHandler: ((value: string) => Promise<void> | void) | null = null;

function openModal(
  config: ModalConfig,
  onConfirm: (value: string) => Promise<void> | void,
) {
  modalConfig.value = config;
  modalHandler = onConfirm;
  modalOpen.value = true;
}

async function handleModalConfirm(value: string) {
  const handler = modalHandler;
  modalOpen.value = false;
  if (handler) {
    try {
      await handler(value);
    } catch (err) {
      uiStore.showToast(
        err instanceof Error ? err.message : String(err),
        'error',
      );
    }
  }
}

function handleNewNotebook(parentId: string | null) {
  openModal(
    {
      mode: 'input',
      title: parentId ? '新增子筆記本' : '新增筆記本',
      placeholder: '輸入筆記本名稱…',
      confirmLabel: '建立',
    },
    async (name) => {
      const nb = await notesStore.createNotebook(name, parentId);
      uiStore.showToast(`已建立筆記本「${nb.name}」`, 'success');
    },
  );
}

function handleRenameNotebook(id: string, currentName: string) {
  openModal(
    {
      mode: 'input',
      title: '重新命名筆記本',
      initialValue: currentName,
      confirmLabel: '儲存',
    },
    async (name) => {
      await notesStore.renameNotebook(id, name);
      uiStore.showToast('已更新筆記本名稱', 'success');
    },
  );
}

function handleDeleteNotebook(id: string, name: string) {
  openModal(
    {
      mode: 'confirm',
      title: `刪除筆記本「${name}」？`,
      description: '筆記本內的筆記不會被刪除，將會自動移至「未分類」。',
      confirmLabel: '確認刪除',
      danger: true,
    },
    async () => {
      await notesStore.deleteNotebook(id);
      uiStore.showToast(`已刪除筆記本「${name}」`);
    },
  );
}

function handleNewTag() {
  openModal(
    {
      mode: 'input',
      title: '新增標籤',
      placeholder: '輸入標籤名稱…',
      confirmLabel: '建立',
    },
    async (name) => {
      const tag = await notesStore.createTag(name);
      uiStore.showToast(`已建立標籤 #${tag.name}`, 'success');
    },
  );
}

function handleDeleteTag(id: string, name: string) {
  openModal(
    {
      mode: 'confirm',
      title: `刪除標籤「#${name}」？`,
      description: '將從所有筆記中移除此標籤，不會刪除筆記本身。',
      confirmLabel: '確認刪除',
      danger: true,
    },
    async () => {
      await notesStore.deleteTag(id);
      uiStore.showToast(`已刪除標籤 #${name}`);
    },
  );
}

function handleDeletePermanent(id: string, title: string) {
  openModal(
    {
      mode: 'confirm',
      title: `永久刪除「${title}」？`,
      description: '此操作無法復原，筆記內容將被永久移除。',
      confirmLabel: '永久刪除',
      danger: true,
    },
    async () => {
      if (notesStore.activeNote?.id === id) {
        await notesStore.deleteActiveNotePermanently();
        uiStore.showToast('已永久刪除筆記');
      }
    },
  );
}

function handleBatchDeletePermanent(ids: string[], onDone: () => void) {
  openModal(
    {
      mode: 'confirm',
      title: `永久刪除選取的 ${ids.length} 篇筆記？`,
      description: '此操作無法復原，選取的筆記與附件關聯將被永久移除。',
      confirmLabel: '永久刪除',
      danger: true,
    },
    async () => {
      const count = await notesStore.batchDeleteNotesPermanently(ids);
      onDone();
      uiStore.showToast(`已永久刪除 ${count} 篇筆記`);
    },
  );
}

function handleRequestLink(initialHref: string, apply: (href: string) => void) {
  openModal(
    {
      mode: 'input',
      title: '插入或編輯連結',
      placeholder: 'https://example.com',
      initialValue: initialHref,
      confirmLabel: '套用',
    },
    (href) => {
      apply(href);
    },
  );
}

function openWebClipper() {
  clipperError.value = null;
  clipperOpen.value = true;
}

async function handleClipSubmit(payload: {
  url: string;
  mode: ClipMode;
  localizeImages: boolean;
}) {
  clipperBusy.value = true;
  clipperError.value = null;
  try {
    const res = await notesStore.clipWebPage(
      payload.url,
      payload.mode,
      payload.localizeImages,
    );
    clipperOpen.value = false;
    if (res.totalImages > 0 && payload.localizeImages) {
      uiStore.showToast(
        `已擷取網頁並離線儲存 ${res.localizedCount}/${res.totalImages} 張圖片`,
        'success',
      );
    } else {
      uiStore.showToast('已成功擷取網頁並建立筆記', 'success');
    }
  } catch (err) {
    clipperError.value = err instanceof Error ? err.message : String(err);
  } finally {
    clipperBusy.value = false;
  }
}

let lastActivityAt = Date.now();
let idleTimer: ReturnType<typeof setInterval> | null = null;
const unlistenFns: UnlistenFn[] = [];

function markActivity() {
  lastActivityAt = Date.now();
}

function handleKeydown(e: KeyboardEvent) {
  markActivity();
  if (uiStore.appLocked) return;
  const mod = e.ctrlKey || e.metaKey;
  if (!mod) return;

  const key = e.key.toLowerCase();
  if (key === 'l' && e.shiftKey) {
    e.preventDefault();
    openWebClipper();
  } else if (key === 'n') {
    e.preventDefault();
    void notesStore.createNewNote();
  } else if (key === 'k') {
    e.preventDefault();
    if (uiStore.noteListCollapsed) {
      uiStore.noteListCollapsed = false;
    }
    noteListRef.value?.focusSearch();
  } else if (key === 'f') {
    e.preventDefault();
    editorPaneRef.value?.openFind(false);
  } else if (key === 'h') {
    e.preventDefault();
    editorPaneRef.value?.openFind(true);
  } else if (key === 's') {
    e.preventDefault();
    void notesStore
      .flushPendingSave()
      .then(() => uiStore.showToast('筆記已儲存', 'success', 1400))
      .catch((err) => uiStore.showToast(`儲存失敗：${String(err)}`, 'error'));
  } else if (key === '\\') {
    e.preventDefault();
    uiStore.toggleFocusMode();
  }
}

function handleBeforeUnload() {
  void notesStore.flushPendingSave();
}

function setWindowHiddenClass(hidden: boolean) {
  document.documentElement.classList.toggle('window-hidden', hidden);
}

function handleVisibilityChange() {
  setWindowHiddenClass(document.hidden);
}

onMounted(async () => {
  uiStore.initThemeListener();
  await uiStore.loadPreferences();
  void notesStore.bootstrap();
  void syncStore.init();
  void updaterStore.init();

  handleVisibilityChange();
  window.addEventListener('keydown', handleKeydown);
  window.addEventListener('mousemove', markActivity, { passive: true });
  window.addEventListener('mousedown', markActivity, { passive: true });
  window.addEventListener('beforeunload', handleBeforeUnload);
  document.addEventListener('visibilitychange', handleVisibilityChange);

  idleTimer = setInterval(() => {
    const mins = uiStore.preferences.appLockIdleMinutes;
    if (
      uiStore.preferences.appLockEnabled &&
      !uiStore.appLocked &&
      mins > 0 &&
      Date.now() - lastActivityAt >= mins * 60_000
    ) {
      uiStore.lockAppNow();
    }
  }, 15_000);

  try {
    unlistenFns.push(
      await listen('tray-quick-note', () => {
        if (!uiStore.appLocked) {
          void notesStore.createNewNote();
        }
      }),
    );
    unlistenFns.push(
      await listen('app-lock-triggered', () => {
        uiStore.lockAppNow();
        void syncStore.refreshStatus();
      }),
    );
    unlistenFns.push(
      await listen<boolean>('window-visibility', (event) => {
        setWindowHiddenClass(!event.payload);
      }),
    );
  } catch {
    // Ignore outside Tauri runtime
  }
});

onBeforeUnmount(() => {
  window.removeEventListener('keydown', handleKeydown);
  window.removeEventListener('mousemove', markActivity);
  window.removeEventListener('mousedown', markActivity);
  window.removeEventListener('beforeunload', handleBeforeUnload);
  document.removeEventListener('visibilitychange', handleVisibilityChange);
  setWindowHiddenClass(false);
  if (idleTimer) clearInterval(idleTimer);
  for (const fn of unlistenFns) fn();
  syncStore.cleanup();
  updaterStore.cleanup();
  void notesStore.flushPendingSave();
});
</script>

<template>
  <div class="h-screen w-screen overflow-hidden flex flex-col bg-[var(--surface-editor)] text-[var(--ink-primary)]">
    <!-- Runtime fallback banner if previewed in regular browser instead of Tauri -->
    <div
      v-if="notesStore.runtimeError"
      class="bg-amber-500/10 border-b border-[var(--border-subtle)] px-4 py-2 text-xs text-amber-700 dark:text-amber-300"
    >
      未連接到 Tauri 本機核心（若於一般瀏覽器開啟請改用 <code class="font-mono">npm run dev:desktop</code>）：{{ notesStore.runtimeError }}
    </div>

    <!-- App Update Banner -->
    <div
      v-if="updaterStore.showBanner && updaterStore.info && !uiStore.appLocked"
      class="flex items-center justify-between gap-3 bg-[var(--accent)] text-white px-4 py-1.5 text-xs shrink-0"
    >
      <div class="flex items-center gap-2 min-w-0">
        <Sparkles class="h-3.5 w-3.5 shrink-0" />
        <span class="truncate">
          發現新版本 <strong>v{{ updaterStore.info.latestVersion }}</strong>
          <template v-if="updaterStore.installing">
            · 正在下載安裝更新<template v-if="updaterStore.progressPercent !== null">（{{ updaterStore.progressPercent }}%）</template>…
          </template>
          <template v-else-if="!updaterStore.info.canSelfUpdate">
            · 您使用的是 {{ updaterStore.info.installKind === 'linux_package' ? '.deb / .rpm 系統安裝包' : '手動安裝版' }}，請前往下載新版覆蓋安裝
          </template>
        </span>
      </div>

      <div class="flex items-center gap-2 shrink-0">
        <button
          v-if="updaterStore.info.canSelfUpdate"
          type="button"
          :disabled="updaterStore.installing"
          class="inline-flex items-center gap-1 rounded-lg bg-white text-[var(--accent)] hover:bg-white/90 px-2.5 py-1 text-[11px] font-semibold disabled:opacity-70 cursor-pointer"
          @click="updaterStore.installUpdate()"
        >
          <Loader2 v-if="updaterStore.installing" class="h-3 w-3 animate-spin" />
          <ArrowDownToLine v-else class="h-3 w-3" />
          <span>{{ updaterStore.installing ? '更新中…' : '立即更新並重啟' }}</span>
        </button>

        <button
          type="button"
          :disabled="updaterStore.installing"
          class="inline-flex items-center gap-1 rounded-lg border border-white/30 hover:bg-white/10 px-2.5 py-1 text-[11px] font-medium disabled:opacity-50 cursor-pointer"
          @click="updaterStore.openDownloadPage()"
        >
          <ExternalLink class="h-3 w-3" />
          <span>{{ updaterStore.info.canSelfUpdate ? '手動下載' : '前往下載新版' }}</span>
        </button>

        <button
          type="button"
          :disabled="updaterStore.installing"
          class="rounded-md p-0.5 hover:bg-white/15 disabled:opacity-40 cursor-pointer"
          title="稍後再提醒"
          @click="updaterStore.dismissBanner()"
        >
          <X class="h-3.5 w-3.5" />
        </button>
      </div>
    </div>

    <div v-if="!uiStore.appLocked" class="flex-1 min-h-0 flex">
      <Sidebar
        v-show="!uiStore.sidebarCollapsed"
        @new-notebook="handleNewNotebook"
        @rename-notebook="handleRenameNotebook"
        @delete-notebook="handleDeleteNotebook"
        @new-tag="handleNewTag"
        @delete-tag="handleDeleteTag"
        @open-web-clipper="openWebClipper"
        @open-import="importModalOpen = true"
        @share-notebook-ai="(id, name) => (aiShareScope = { kind: 'notebook', notebookId: id, name })"
        @share-tag-ai="(id, name) => (aiShareScope = { kind: 'tag', tagId: id, name })"
      />

      <NoteList
        v-show="!uiStore.noteListCollapsed"
        ref="noteListRef"
        @request-batch-delete-permanent="handleBatchDeletePermanent"
        @request-share-ai="(scope) => (aiShareScope = scope)"
      />

      <EditorPane
        ref="editorPaneRef"
        @request-delete-permanent="handleDeletePermanent"
        @request-link="handleRequestLink"
        @request-share-ai="(scope) => (aiShareScope = scope)"
      />
    </div>

    <!-- Global Toast -->
    <Transition
      enter-active-class="transition duration-150 ease-out"
      enter-from-class="opacity-0 translate-y-2"
      leave-active-class="transition duration-150 ease-in"
      leave-to-class="opacity-0 translate-y-2"
    >
      <div
        v-if="uiStore.toast"
        class="fixed bottom-5 right-5 z-50 rounded-xl px-4 py-2.5 text-xs font-medium shadow-md border"
        :class="
          uiStore.toast.type === 'error'
            ? 'bg-rose-600/95 text-white border-rose-500/40'
            : uiStore.toast.type === 'success'
              ? 'bg-[var(--surface-elevated)] text-[var(--ink-primary)] border-[var(--border-strong)]'
              : 'bg-[var(--surface-elevated)] text-[var(--ink-secondary)] border-[var(--border-subtle)]'
        "
      >
        {{ uiStore.toast.message }}
      </div>
    </Transition>

    <InputModal
      :open="modalOpen"
      :config="modalConfig"
      @close="modalOpen = false"
      @confirm="handleModalConfirm"
    />

    <WebClipperModal
      :open="clipperOpen"
      :busy="clipperBusy"
      :error="clipperError"
      @close="clipperOpen = false"
      @submit="handleClipSubmit"
    />

    <SyncSettingsModal />
    <AppSettingsModal />
    <ImportModal :open="importModalOpen" @close="importModalOpen = false" />
    <ShareForAiModal
      v-if="aiShareScope"
      :scope="aiShareScope"
      @close="aiShareScope = null"
    />
    <AppLockOverlay />
  </div>
</template>
