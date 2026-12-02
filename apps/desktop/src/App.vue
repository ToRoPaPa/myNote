<script setup lang="ts">
import { onBeforeUnmount, onMounted, ref } from 'vue';
import { listen, type UnlistenFn } from '@tauri-apps/api/event';
import { useNotesStore } from '@/stores/notes';
import { useSyncStore } from '@/stores/sync';
import { useUiStore } from '@/stores/ui';
import Sidebar from '@/components/Sidebar.vue';
import NoteList from '@/components/NoteList.vue';
import EditorPane from '@/components/EditorPane.vue';
import InputModal, { type ModalConfig } from '@/components/InputModal.vue';
import ImportModal from '@/components/ImportModal.vue';
import WebClipperModal from '@/components/WebClipperModal.vue';
import SyncSettingsModal from '@/components/SyncSettingsModal.vue';
import AppSettingsModal from '@/components/AppSettingsModal.vue';
import AppLockOverlay from '@/components/AppLockOverlay.vue';
import type { ClipMode } from '@/utils/webclipper';

const notesStore = useNotesStore();
const syncStore = useSyncStore();
const uiStore = useUiStore();

const noteListRef = ref<InstanceType<typeof NoteList> | null>(null);

const clipperOpen = ref(false);
const clipperBusy = ref(false);
const clipperError = ref<string | null>(null);
const importModalOpen = ref(false);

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
  } else if (key === 's') {
    e.preventDefault();
    void notesStore
      .flushPendingSave()
      .then(() => uiStore.showToast('筆記已儲存', 'success', 1400));
  } else if (key === '\\') {
    e.preventDefault();
    uiStore.toggleFocusMode();
  }
}

function handleBeforeUnload() {
  void notesStore.flushPendingSave();
}

onMounted(async () => {
  uiStore.initThemeListener();
  await uiStore.loadPreferences();
  void notesStore.bootstrap();
  void syncStore.init();

  window.addEventListener('keydown', handleKeydown);
  window.addEventListener('mousemove', markActivity, { passive: true });
  window.addEventListener('mousedown', markActivity, { passive: true });
  window.addEventListener('beforeunload', handleBeforeUnload);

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
  } catch {
    // Ignore outside Tauri runtime
  }
});

onBeforeUnmount(() => {
  window.removeEventListener('keydown', handleKeydown);
  window.removeEventListener('mousemove', markActivity);
  window.removeEventListener('mousedown', markActivity);
  window.removeEventListener('beforeunload', handleBeforeUnload);
  if (idleTimer) clearInterval(idleTimer);
  for (const fn of unlistenFns) fn();
  syncStore.cleanup();
  void notesStore.flushPendingSave();
});
</script>

<template>
  <div class="h-screen w-screen overflow-hidden flex flex-col bg-white dark:bg-neutral-950 text-neutral-900 dark:text-neutral-100">
    <!-- Runtime fallback banner if previewed in regular browser instead of Tauri -->
    <div
      v-if="notesStore.runtimeError"
      class="bg-amber-50 dark:bg-amber-950/60 border-b border-amber-200 dark:border-amber-900 px-4 py-2 text-xs text-amber-800 dark:text-amber-200"
    >
      未連接到 Tauri 本機核心（若於一般瀏覽器開啟請改用 <code class="font-mono">npm run dev:desktop</code>）：{{ notesStore.runtimeError }}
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
      />

      <NoteList
        v-show="!uiStore.noteListCollapsed"
        ref="noteListRef"
      />

      <EditorPane
        @request-delete-permanent="handleDeletePermanent"
        @request-link="handleRequestLink"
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
        class="fixed bottom-5 right-5 z-50 rounded-xl px-4 py-2.5 text-xs font-medium shadow-lg border"
        :class="
          uiStore.toast.type === 'error'
            ? 'bg-rose-600 text-white border-rose-700'
            : uiStore.toast.type === 'success'
              ? 'bg-neutral-900 dark:bg-neutral-100 text-white dark:text-neutral-900 border-neutral-800 dark:border-neutral-200'
              : 'bg-neutral-800 text-white border-neutral-700'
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
    <AppLockOverlay />
  </div>
</template>
