import { computed, ref } from 'vue';
import { defineStore } from 'pinia';
import type { AppPreferences, UpdateAppPreferencesInput } from '@mynote/shared';
import * as api from '@/api/tauri';

export type ThemePreference = 'system' | 'light' | 'dark';
export type NoteSortField = 'updatedAt' | 'createdAt' | 'title';
export type NoteSortDirection = 'desc' | 'asc';

export interface ToastMessage {
  message: string;
  type: 'info' | 'success' | 'error';
}

const THEME_STORAGE_KEY = 'mynote-theme';
const SORT_FIELD_STORAGE_KEY = 'mynote-sort-field';
const SORT_DIR_STORAGE_KEY = 'mynote-sort-dir';
const OUTLINE_OPEN_STORAGE_KEY = 'mynote-outline-open';

function loadInitialTheme(): ThemePreference {
  const saved = localStorage.getItem(THEME_STORAGE_KEY);
  if (saved === 'light' || saved === 'dark' || saved === 'system') {
    return saved;
  }
  return 'system';
}

function loadInitialSortField(): NoteSortField {
  const saved = localStorage.getItem(SORT_FIELD_STORAGE_KEY);
  if (saved === 'updatedAt' || saved === 'createdAt' || saved === 'title') {
    return saved;
  }
  return 'updatedAt';
}

function loadInitialSortDirection(): NoteSortDirection {
  const saved = localStorage.getItem(SORT_DIR_STORAGE_KEY);
  if (saved === 'asc' || saved === 'desc') {
    return saved;
  }
  return 'desc';
}

export const useUiStore = defineStore('ui', () => {
  const theme = ref<ThemePreference>(loadInitialTheme());
  const noteSortField = ref<NoteSortField>(loadInitialSortField());
  const noteSortDirection = ref<NoteSortDirection>(loadInitialSortDirection());
  const systemPrefersDark = ref<boolean>(
    typeof window !== 'undefined' &&
      window.matchMedia('(prefers-color-scheme: dark)').matches,
  );
  const sidebarCollapsed = ref(false);
  const noteListCollapsed = ref(false);
  const outlineOpen = ref<boolean>(
    localStorage.getItem(OUTLINE_OPEN_STORAGE_KEY) === 'true',
  );
  const toast = ref<ToastMessage | null>(null);

  const settingsModalOpen = ref(false);
  const appLocked = ref(false);
  const preferences = ref<AppPreferences>({
    closeToTray: true,
    globalShortcutEnabled: true,
    appLockEnabled: false,
    appLockIdleMinutes: 15,
  });

  let toastTimer: ReturnType<typeof setTimeout> | null = null;
  let mediaListenerAttached = false;

  const isDark = computed(() => {
    if (theme.value === 'dark') return true;
    if (theme.value === 'light') return false;
    return systemPrefersDark.value;
  });

  const focusMode = computed(
    () => sidebarCollapsed.value && noteListCollapsed.value,
  );

  function applyThemeClass() {
    if (typeof document === 'undefined') return;
    document.documentElement.classList.toggle('dark', isDark.value);
  }

  function initThemeListener() {
    applyThemeClass();
    if (mediaListenerAttached || typeof window === 'undefined') return;
    mediaListenerAttached = true;
    const mq = window.matchMedia('(prefers-color-scheme: dark)');
    mq.addEventListener('change', (e) => {
      systemPrefersDark.value = e.matches;
      applyThemeClass();
    });
  }

  function setTheme(next: ThemePreference) {
    theme.value = next;
    localStorage.setItem(THEME_STORAGE_KEY, next);
    applyThemeClass();
  }

  function cycleTheme() {
    const order: ThemePreference[] = ['system', 'light', 'dark'];
    const idx = order.indexOf(theme.value);
    setTheme(order[(idx + 1) % order.length]);
  }

  function toggleSidebar() {
    sidebarCollapsed.value = !sidebarCollapsed.value;
  }

  function toggleOutline() {
    outlineOpen.value = !outlineOpen.value;
    localStorage.setItem(OUTLINE_OPEN_STORAGE_KEY, String(outlineOpen.value));
  }

  function toggleFocusMode() {
    const next = !focusMode.value;
    sidebarCollapsed.value = next;
    noteListCollapsed.value = next;
  }

  function showToast(
    message: string,
    type: ToastMessage['type'] = 'info',
    durationMs = 2600,
  ) {
    if (toastTimer) clearTimeout(toastTimer);
    toast.value = { message, type };
    toastTimer = setTimeout(() => {
      toast.value = null;
    }, durationMs);
  }

  async function loadPreferences() {
    try {
      const prefs = await api.getAppPreferences();
      preferences.value = prefs;
      if (prefs.appLockEnabled) {
        appLocked.value = true;
      }
    } catch {
      // Ignore outside Tauri runtime
    }
  }

  async function updatePreferences(patch: UpdateAppPreferencesInput) {
    preferences.value = await api.updateAppPreferences(patch);
  }

  async function setLockPasscode(
    currentPasscode: string | null,
    newPasscode: string,
  ) {
    preferences.value = await api.setAppLockPasscode(
      currentPasscode,
      newPasscode,
    );
  }

  async function clearLockPasscode(currentPasscode: string) {
    preferences.value = await api.clearAppLockPasscode(currentPasscode);
    appLocked.value = false;
  }

  async function unlockApp(passcode: string): Promise<boolean> {
    const ok = await api.verifyAppLockPasscode(passcode);
    if (ok) {
      appLocked.value = false;
    }
    return ok;
  }

  function lockAppNow() {
    if (preferences.value.appLockEnabled) {
      appLocked.value = true;
    }
  }

  function setNoteSortField(field: NoteSortField) {
    noteSortField.value = field;
    localStorage.setItem(SORT_FIELD_STORAGE_KEY, field);
  }

  function setNoteSortDirection(dir: NoteSortDirection) {
    noteSortDirection.value = dir;
    localStorage.setItem(SORT_DIR_STORAGE_KEY, dir);
  }

  function toggleNoteSortDirection() {
    setNoteSortDirection(noteSortDirection.value === 'desc' ? 'asc' : 'desc');
  }

  return {
    theme,
    noteSortField,
    noteSortDirection,
    isDark,
    sidebarCollapsed,
    noteListCollapsed,
    outlineOpen,
    focusMode,
    toast,
    settingsModalOpen,
    appLocked,
    preferences,
    initThemeListener,
    setTheme,
    cycleTheme,
    toggleSidebar,
    toggleOutline,
    toggleFocusMode,
    showToast,
    loadPreferences,
    updatePreferences,
    setLockPasscode,
    clearLockPasscode,
    unlockApp,
    lockAppNow,
    setNoteSortField,
    setNoteSortDirection,
    toggleNoteSortDirection,
  };
});
