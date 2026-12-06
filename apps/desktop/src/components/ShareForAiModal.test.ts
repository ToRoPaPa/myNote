// @vitest-environment jsdom
import { createApp, h, nextTick } from 'vue';
import { createPinia, setActivePinia } from 'pinia';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { Note, NoteListItem } from '@mynote/shared';

const { getNoteMock, listNotesMock, openExternalUrlMock } = vi.hoisted(() => ({
  getNoteMock: vi.fn(),
  listNotesMock: vi.fn(),
  openExternalUrlMock: vi.fn().mockResolvedValue(undefined),
}));

vi.mock('@/api/tauri', () => ({
  getNote: getNoteMock,
  listNotes: listNotesMock,
}));

vi.mock('@tauri-apps/plugin-shell', () => ({
  open: openExternalUrlMock,
}));

vi.mock('@tauri-apps/plugin-dialog', () => ({
  save: vi.fn().mockResolvedValue(null),
}));

vi.mock('@tauri-apps/plugin-fs', () => ({
  writeTextFile: vi.fn().mockResolvedValue(undefined),
}));

import { useNotesStore } from '@/stores/notes';
import ShareForAiModal from './ShareForAiModal.vue';

function makeNoteItem(id: string, notebookId: string, title: string): NoteListItem {
  return {
    id,
    notebookId,
    title,
    excerpt: '',
    editorMode: 'wysiwyg',
    sourceUrl: null,
    isPinned: false,
    isTrashed: false,
    trashedAt: null,
    createdAt: '2026-12-01T00:00:00Z',
    updatedAt: '2026-12-05T00:00:00Z',
    version: 1,
    dirty: false,
  };
}

function makeNote(id: string, notebookId: string, title: string, body: string): Note {
  return {
    ...makeNoteItem(id, notebookId, title),
    contentHtml: `<p>${body}</p>`,
    contentPlain: body,
    deletedAt: null,
    tags: [],
  };
}

async function flushPromises() {
  await Promise.resolve();
  await new Promise((resolve) => setTimeout(resolve, 0));
  await nextTick();
  await new Promise((resolve) => setTimeout(resolve, 0));
  await nextTick();
}

describe('ShareForAiModal', () => {
  const showModal = vi.fn();
  const originalShowModal = Object.getOwnPropertyDescriptor(
    HTMLDialogElement.prototype,
    'showModal',
  );
  const originalClipboard = Object.getOwnPropertyDescriptor(navigator, 'clipboard');
  const originalMatchMedia = Object.getOwnPropertyDescriptor(window, 'matchMedia');
  const writeTextMock = vi.fn().mockResolvedValue(undefined);

  beforeEach(() => {
    vi.clearAllMocks();
    Object.defineProperty(HTMLDialogElement.prototype, 'showModal', {
      configurable: true,
      value: showModal,
    });
    Object.defineProperty(navigator, 'clipboard', {
      configurable: true,
      value: { writeText: writeTextMock },
    });
    Object.defineProperty(window, 'matchMedia', {
      configurable: true,
      value: vi.fn().mockReturnValue({
        matches: false,
        addEventListener: vi.fn(),
        removeEventListener: vi.fn(),
      }),
    });
  });

  afterEach(() => {
    if (originalShowModal) {
      Object.defineProperty(HTMLDialogElement.prototype, 'showModal', originalShowModal);
    } else {
      Reflect.deleteProperty(HTMLDialogElement.prototype, 'showModal');
    }
    if (originalClipboard) {
      Object.defineProperty(navigator, 'clipboard', originalClipboard);
    } else {
      Reflect.deleteProperty(navigator, 'clipboard');
    }
    if (originalMatchMedia) {
      Object.defineProperty(window, 'matchMedia', originalMatchMedia);
    } else {
      Reflect.deleteProperty(window, 'matchMedia');
    }
  });

  it('loads notebook + sub-notebook notes, toggles sub-notebooks, copies preset text, and opens ChatGPT', async () => {
    const pinia = createPinia();
    setActivePinia(pinia);
    const notesStore = useNotesStore();
    notesStore.notebooks = [
      {
        id: 'nb-root',
        parentId: null,
        name: 'AI 研究',
        icon: null,
        color: null,
        sortOrder: 0,
        createdAt: '',
        updatedAt: '',
        deletedAt: null,
        version: 1,
        dirty: false,
      },
      {
        id: 'nb-child',
        parentId: 'nb-root',
        name: 'Prompt 實驗',
        icon: null,
        color: null,
        sortOrder: 0,
        createdAt: '',
        updatedAt: '',
        deletedAt: null,
        version: 1,
        dirty: false,
      },
    ];

    listNotesMock.mockImplementation(async ({ notebookId }: { notebookId?: string }) => {
      if (notebookId === 'nb-root') return [makeNoteItem('n1', 'nb-root', '總覽')];
      if (notebookId === 'nb-child') return [makeNoteItem('n2', 'nb-child', '範例技巧')];
      return [];
    });

    getNoteMock.mockImplementation(async (id: string) => {
      if (id === 'n1') return makeNote('n1', 'nb-root', '總覽', '主筆記本內容');
      return makeNote('n2', 'nb-child', '範例技巧', '子筆記本內容');
    });

    const host = document.createElement('div');
    document.body.append(host);
    const app = createApp({
      render: () =>
        h(ShareForAiModal, {
          scope: { kind: 'notebook', notebookId: 'nb-root', name: 'AI 研究' },
        }),
    });
    app.use(pinia);

    try {
      app.mount(host);
      await flushPromises();

      expect(showModal).toHaveBeenCalledTimes(1);
      expect(host.textContent).toContain('共 2 篇筆記');
      expect(host.textContent).toContain('包含子筆記本（額外 1 個子筆記本）');

      const presetBtn = [...host.querySelectorAll('button')].find(
        (btn) => btn.textContent?.trim() === '重點摘要',
      )!;
      presetBtn.click();
      await nextTick();

      const copyBtn = [...host.querySelectorAll('button')].find((btn) =>
        btn.textContent?.includes('複製內容'),
      )!;
      copyBtn.click();
      await flushPromises();

      expect(writeTextMock).toHaveBeenCalledTimes(1);
      const copied = writeTextMock.mock.calls[0][0] as string;
      expect(copied).toContain('重點摘要與關鍵結論');
      expect(copied).toContain('AI 研究 / Prompt 實驗');
      expect(copied).toContain('主筆記本內容');
      expect(copied).toContain('子筆記本內容');

      const subCheckbox = [...host.querySelectorAll<HTMLInputElement>('input[type="checkbox"]')][0];
      subCheckbox.click();
      await flushPromises();

      expect(host.textContent).toContain('共 1 篇筆記');

      const chatgptBtn = [...host.querySelectorAll('button')].find(
        (btn) => btn.textContent?.trim() === 'ChatGPT',
      )!;
      chatgptBtn.click();
      await flushPromises();

      expect(writeTextMock).toHaveBeenCalledTimes(2);
      expect(writeTextMock.mock.calls[1][0]).not.toContain('子筆記本內容');
      expect(openExternalUrlMock).toHaveBeenCalledWith('https://chatgpt.com/');
    } finally {
      app.unmount();
      host.remove();
    }
  });
});
