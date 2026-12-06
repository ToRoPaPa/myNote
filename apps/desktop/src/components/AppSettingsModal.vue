<script setup lang="ts">
import { ref, watch } from 'vue';
import {
  ArrowDownToLine,
  ExternalLink,
  Keyboard,
  Loader2,
  Lock,
  Monitor,
  Moon,
  RefreshCw,
  Settings,
  Shield,
  Sun,
  X,
} from 'lucide-vue-next';
import { useUiStore } from '@/stores/ui';
import { formatInstallKindLabel, useUpdaterStore } from '@/stores/updater';

const uiStore = useUiStore();
const updaterStore = useUpdaterStore();

const currentPasscode = ref('');
const newPasscode = ref('');
const confirmPasscode = ref('');
const disablePasscode = ref('');
const errorMsg = ref<string | null>(null);
const busy = ref(false);

watch(
  () => uiStore.settingsModalOpen,
  (isOpen) => {
    if (isOpen) {
      errorMsg.value = null;
      currentPasscode.value = '';
      newPasscode.value = '';
      confirmPasscode.value = '';
      disablePasscode.value = '';
      if (!updaterStore.info && !updaterStore.checking) {
        void updaterStore.checkForUpdates(true);
      }
    }
  },
);

async function handleSavePasscode() {
  errorMsg.value = null;
  if (newPasscode.value !== confirmPasscode.value) {
    errorMsg.value = '兩次輸入的新密碼不一致';
    return;
  }
  busy.value = true;
  try {
    await uiStore.setLockPasscode(
      uiStore.preferences.appLockEnabled ? currentPasscode.value : null,
      newPasscode.value,
    );
    currentPasscode.value = '';
    newPasscode.value = '';
    confirmPasscode.value = '';
    uiStore.showToast('已更新應用程式鎖定密碼', 'success');
  } catch (err) {
    errorMsg.value = err instanceof Error ? err.message : String(err);
  } finally {
    busy.value = false;
  }
}

async function handleDisableLock() {
  errorMsg.value = null;
  busy.value = true;
  try {
    await uiStore.clearLockPasscode(disablePasscode.value);
    disablePasscode.value = '';
    uiStore.showToast('已停用應用程式鎖定');
  } catch (err) {
    errorMsg.value = err instanceof Error ? err.message : String(err);
  } finally {
    busy.value = false;
  }
}
</script>

<template>
  <Teleport to="body">
    <div
      v-if="uiStore.settingsModalOpen"
      class="fixed inset-0 z-50 flex items-center justify-center bg-black/35 backdrop-blur-[2px] p-4"
      @mousedown.self="uiStore.settingsModalOpen = false"
    >
      <div class="w-full max-w-lg max-h-[85vh] flex flex-col rounded-2xl border border-[var(--border-subtle)] bg-[var(--surface-elevated)] shadow-2xl overflow-hidden">
        <header class="flex items-center justify-between border-b border-[var(--border-subtle)] px-5 py-3.5">
          <div class="flex items-center gap-2">
            <Settings class="h-4 w-4 text-[var(--accent)]" />
            <h3 class="text-sm font-semibold text-[var(--ink-primary)]">應用程式設定</h3>
          </div>
          <button
            type="button"
            class="rounded-lg p-1 text-[var(--ink-muted)] hover:text-[var(--ink-primary)] hover:bg-[var(--surface-hover)] transition cursor-pointer"
            @click="uiStore.settingsModalOpen = false"
          >
            <X class="h-4 w-4" />
          </button>
        </header>

        <div class="flex-1 overflow-y-auto p-5 space-y-6 text-xs">
          <!-- Appearance -->
          <section class="space-y-2.5">
            <h4 class="font-semibold text-[var(--ink-secondary)]">外觀主題</h4>
            <div class="grid grid-cols-3 gap-2">
              <button
                type="button"
                class="flex items-center justify-center gap-1.5 rounded-xl border py-2 transition cursor-pointer"
                :class="
                  uiStore.theme === 'system'
                    ? 'border-[var(--accent)] bg-[var(--accent-soft)] text-[var(--accent)] font-medium'
                    : 'border-[var(--border-subtle)] text-[var(--ink-secondary)] hover:bg-[var(--surface-hover)]'
                "
                @click="uiStore.setTheme('system')"
              >
                <Monitor class="h-3.5 w-3.5" />
                <span>跟隨系統</span>
              </button>
              <button
                type="button"
                class="flex items-center justify-center gap-1.5 rounded-xl border py-2 transition cursor-pointer"
                :class="
                  uiStore.theme === 'light'
                    ? 'border-[var(--accent)] bg-[var(--accent-soft)] text-[var(--accent)] font-medium'
                    : 'border-[var(--border-subtle)] text-[var(--ink-secondary)] hover:bg-[var(--surface-hover)]'
                "
                @click="uiStore.setTheme('light')"
              >
                <Sun class="h-3.5 w-3.5" />
                <span>淺色</span>
              </button>
              <button
                type="button"
                class="flex items-center justify-center gap-1.5 rounded-xl border py-2 transition cursor-pointer"
                :class="
                  uiStore.theme === 'dark'
                    ? 'border-[var(--accent)] bg-[var(--accent-soft)] text-[var(--accent)] font-medium'
                    : 'border-[var(--border-subtle)] text-[var(--ink-secondary)] hover:bg-[var(--surface-hover)]'
                "
                @click="uiStore.setTheme('dark')"
              >
                <Moon class="h-3.5 w-3.5" />
                <span>深色</span>
              </button>
            </div>
          </section>

          <!-- Desktop OS Integration -->
          <section class="space-y-2.5">
            <h4 class="font-semibold text-[var(--ink-secondary)]">桌面系統整合</h4>
            <label class="flex items-center justify-between rounded-xl border border-[var(--border-subtle)] px-3.5 py-2.5 cursor-pointer hover:bg-[var(--surface-hover)]/50 transition">
              <div>
                <div class="font-medium text-[var(--ink-primary)]">關閉視窗時縮小至系統匣（System Tray）</div>
                <div class="text-[11px] text-[var(--ink-muted)]">
                  保持背景自動同步與全域快速記筆記常駐運作
                </div>
              </div>
              <input
                :checked="uiStore.preferences.closeToTray"
                type="checkbox"
                class="h-4 w-4 accent-[var(--accent)]"
                @change="
                  uiStore.updatePreferences({
                    closeToTray: ($event.target as HTMLInputElement).checked,
                  })
                "
              />
            </label>

            <label class="flex items-center justify-between rounded-xl border border-[var(--border-subtle)] px-3.5 py-2.5 cursor-pointer hover:bg-[var(--surface-hover)]/50 transition">
              <div>
                <div class="font-medium text-[var(--ink-primary)]">啟用全域快速記筆記快捷鍵</div>
                <div class="text-[11px] text-[var(--ink-muted)]">
                  快捷鍵 <code class="font-mono">Ctrl/Cmd + Shift + Alt + N</code>（變更後重啟生效）
                </div>
              </div>
              <input
                :checked="uiStore.preferences.globalShortcutEnabled"
                type="checkbox"
                class="h-4 w-4 accent-[var(--accent)]"
                @change="
                  uiStore.updatePreferences({
                    globalShortcutEnabled: ($event.target as HTMLInputElement).checked,
                  })
                "
              />
            </label>
          </section>

          <!-- App Lock -->
          <section class="space-y-3">
            <div class="flex items-center justify-between">
              <h4 class="font-semibold text-[var(--ink-secondary)] inline-flex items-center gap-1.5">
                <Shield class="h-3.5 w-3.5 text-[var(--accent)]" />
                <span>應用程式本機上鎖（App Lock）</span>
              </h4>
              <button
                v-if="uiStore.preferences.appLockEnabled"
                type="button"
                class="inline-flex items-center gap-1 rounded-lg bg-amber-500/15 text-amber-700 dark:text-amber-300 px-2.5 py-1 font-medium hover:bg-amber-500/25 cursor-pointer"
                @click="
                  uiStore.settingsModalOpen = false;
                  uiStore.lockAppNow();
                "
              >
                <Lock class="h-3 w-3" />
                <span>立即鎖定</span>
              </button>
            </div>

            <div class="flex items-center justify-between rounded-xl border border-[var(--border-subtle)] px-3.5 py-2">
              <span class="text-[var(--ink-primary)]">閒置自動上鎖時間</span>
              <select
                :value="uiStore.preferences.appLockIdleMinutes"
                class="rounded-lg border border-[var(--border-subtle)] bg-[var(--surface-subtle)] px-2 py-1 text-xs text-[var(--ink-primary)] focus:outline-none focus:border-[var(--accent)]"
                @change="
                  uiStore.updatePreferences({
                    appLockIdleMinutes: Number(($event.target as HTMLSelectElement).value),
                  })
                "
              >
                <option :value="0">關閉</option>
                <option :value="5">5 分鐘</option>
                <option :value="15">15 分鐘</option>
                <option :value="30">30 分鐘</option>
                <option :value="60">60 分鐘</option>
              </select>
            </div>

            <form class="space-y-2 rounded-xl border border-[var(--border-subtle)] p-3" @submit.prevent="handleSavePasscode">
              <div class="font-medium text-[var(--ink-secondary)]">
                {{ uiStore.preferences.appLockEnabled ? '變更本機鎖定密碼' : '設定本機鎖定密碼（至少 4 碼）' }}
              </div>
              <input
                v-if="uiStore.preferences.appLockEnabled"
                v-model="currentPasscode"
                type="password"
                placeholder="目前鎖定密碼"
                class="w-full rounded-lg border border-[var(--border-subtle)] bg-[var(--surface-subtle)] px-2.5 py-1.5 text-[var(--ink-primary)] placeholder:text-[var(--ink-muted)] focus:outline-none focus:border-[var(--accent)]"
              />
              <div class="grid grid-cols-2 gap-2">
                <input
                  v-model="newPasscode"
                  type="password"
                  placeholder="新鎖定密碼"
                  class="rounded-lg border border-[var(--border-subtle)] bg-[var(--surface-subtle)] px-2.5 py-1.5 text-[var(--ink-primary)] placeholder:text-[var(--ink-muted)] focus:outline-none focus:border-[var(--accent)]"
                />
                <input
                  v-model="confirmPasscode"
                  type="password"
                  placeholder="確認新密碼"
                  class="rounded-lg border border-[var(--border-subtle)] bg-[var(--surface-subtle)] px-2.5 py-1.5 text-[var(--ink-primary)] placeholder:text-[var(--ink-muted)] focus:outline-none focus:border-[var(--accent)]"
                />
              </div>
              <button
                type="submit"
                :disabled="busy || newPasscode.length < 4"
                class="rounded-lg bg-[var(--accent)] hover:bg-[var(--accent-hover)] text-white px-3 py-1.5 font-medium disabled:opacity-50 transition cursor-pointer"
              >
                {{ uiStore.preferences.appLockEnabled ? '更新鎖定密碼' : '啟用應用程式鎖定' }}
              </button>
            </form>

            <form
              v-if="uiStore.preferences.appLockEnabled"
              class="flex items-center gap-2 rounded-xl border border-rose-500/25 p-3"
              @submit.prevent="handleDisableLock"
            >
              <input
                v-model="disablePasscode"
                type="password"
                placeholder="輸入目前密碼以停用鎖定"
                class="flex-1 rounded-lg border border-[var(--border-subtle)] bg-[var(--surface-subtle)] px-2.5 py-1.5 text-[var(--ink-primary)] placeholder:text-[var(--ink-muted)] focus:outline-none focus:border-[var(--accent)]"
              />
              <button
                type="submit"
                :disabled="busy || !disablePasscode"
                class="rounded-lg bg-rose-600/90 hover:bg-rose-600 text-white px-3 py-1.5 font-medium disabled:opacity-50 transition cursor-pointer"
              >
                停用鎖定
              </button>
            </form>

            <p v-if="errorMsg" class="text-rose-600 dark:text-rose-400">
              {{ errorMsg }}
            </p>
          </section>

          <!-- Version & Software Updates -->
          <section class="space-y-2.5">
            <div class="flex items-center justify-between">
              <h4 class="font-semibold text-[var(--ink-secondary)]">
                版本與軟體更新
              </h4>
              <button
                type="button"
                :disabled="updaterStore.checking || updaterStore.installing"
                class="inline-flex items-center gap-1 rounded-lg border border-[var(--border-subtle)] px-2.5 py-1 text-[11px] font-medium text-[var(--ink-secondary)] hover:bg-[var(--surface-hover)] hover:text-[var(--ink-primary)] disabled:opacity-50 transition cursor-pointer"
                @click="updaterStore.checkForUpdates(false)"
              >
                <RefreshCw
                  class="h-3 w-3"
                  :class="{ 'animate-spin': updaterStore.checking }"
                />
                <span>{{ updaterStore.checking ? '檢查中…' : '檢查更新' }}</span>
              </button>
            </div>

            <div class="rounded-xl border border-[var(--border-subtle)] p-3 space-y-2">
              <div class="flex items-center justify-between">
                <span class="text-[var(--ink-secondary)]">
                  目前版本：<code class="font-mono font-semibold text-[var(--ink-primary)]">v{{ updaterStore.info?.currentVersion ?? '0.1.11' }}</code>
                </span>
                <span class="text-[11px] text-[var(--ink-muted)]">
                  {{ formatInstallKindLabel(updaterStore.info?.installKind) }}
                </span>
              </div>

              <div
                v-if="updaterStore.hasUpdate && updaterStore.info"
                class="flex items-center justify-between gap-2 rounded-lg bg-[var(--accent-soft)] border border-[var(--border-subtle)] px-3 py-2"
              >
                <span class="text-[var(--accent)] font-medium">
                  發現新版 v{{ updaterStore.info.latestVersion }}
                  <template v-if="updaterStore.progressPercent !== null">
                    （{{ updaterStore.progressPercent }}%）
                  </template>
                </span>
                <div class="flex items-center gap-1.5">
                  <button
                    v-if="updaterStore.info.canSelfUpdate"
                    type="button"
                    :disabled="updaterStore.installing"
                    class="inline-flex items-center gap-1 rounded-lg bg-[var(--accent)] hover:bg-[var(--accent-hover)] text-white px-2.5 py-1 text-[11px] font-medium disabled:opacity-60 transition cursor-pointer"
                    @click="updaterStore.installUpdate()"
                  >
                    <Loader2 v-if="updaterStore.installing" class="h-3 w-3 animate-spin" />
                    <ArrowDownToLine v-else class="h-3 w-3" />
                    <span>{{ updaterStore.installing ? '更新中…' : '立即更新' }}</span>
                  </button>
                  <button
                    type="button"
                    :disabled="updaterStore.installing"
                    class="inline-flex items-center gap-1 rounded-lg border border-[var(--border-subtle)] bg-[var(--surface-elevated)] px-2.5 py-1 text-[11px] font-medium text-[var(--ink-secondary)] hover:bg-[var(--surface-hover)] cursor-pointer"
                    @click="updaterStore.openDownloadPage()"
                  >
                    <ExternalLink class="h-3 w-3" />
                    <span>下載頁</span>
                  </button>
                </div>
              </div>
            </div>
          </section>

          <!-- Keyboard Shortcuts Reference -->
          <section class="space-y-2">
            <h4 class="font-semibold text-[var(--ink-secondary)] inline-flex items-center gap-1.5">
              <Keyboard class="h-3.5 w-3.5 text-[var(--accent)]" />
              <span>常用快捷鍵</span>
            </h4>
            <div class="grid grid-cols-2 gap-1.5 text-[11px] text-[var(--ink-secondary)]">
              <div class="flex justify-between rounded-lg bg-[var(--surface-subtle)] px-2.5 py-1.5">
                <span>新增筆記</span>
                <kbd class="font-mono text-[var(--ink-muted)]">Ctrl/Cmd + N</kbd>
              </div>
              <div class="flex justify-between rounded-lg bg-[var(--surface-subtle)] px-2.5 py-1.5">
                <span>搜尋筆記</span>
                <kbd class="font-mono text-[var(--ink-muted)]">Ctrl/Cmd + K</kbd>
              </div>
              <div class="flex justify-between rounded-lg bg-[var(--surface-subtle)] px-2.5 py-1.5">
                <span>筆記內尋找</span>
                <kbd class="font-mono text-[var(--ink-muted)]">Ctrl/Cmd + F</kbd>
              </div>
              <div class="flex justify-between rounded-lg bg-[var(--surface-subtle)] px-2.5 py-1.5">
                <span>筆記內取代</span>
                <kbd class="font-mono text-[var(--ink-muted)]">Ctrl/Cmd + H</kbd>
              </div>
              <div class="flex justify-between rounded-lg bg-[var(--surface-subtle)] px-2.5 py-1.5">
                <span>擷取網頁</span>
                <kbd class="font-mono text-[var(--ink-muted)]">Ctrl/Cmd + Shift + L</kbd>
              </div>
              <div class="flex justify-between rounded-lg bg-[var(--surface-subtle)] px-2.5 py-1.5">
                <span>專注模式</span>
                <kbd class="font-mono text-[var(--ink-muted)]">Ctrl/Cmd + \</kbd>
              </div>
              <div class="flex justify-between rounded-lg bg-[var(--surface-subtle)] px-2.5 py-1.5">
                <span>立即存檔</span>
                <kbd class="font-mono text-[var(--ink-muted)]">Ctrl/Cmd + S</kbd>
              </div>
              <div class="flex justify-between rounded-lg bg-[var(--surface-subtle)] px-2.5 py-1.5">
                <span>全域快速記筆記</span>
                <kbd class="font-mono text-[var(--ink-muted)]">Ctrl/Cmd+Shift+Alt+N</kbd>
              </div>
            </div>
          </section>
        </div>
      </div>
    </div>
  </Teleport>
</template>
