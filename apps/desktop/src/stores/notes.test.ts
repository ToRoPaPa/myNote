// @vitest-environment jsdom
import { createPinia, setActivePinia } from 'pinia';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { Note } from '@mynote/shared';
import * as api from '@/api/tauri';
import { useNotesStore } from './notes';

vi.mock('@/api/tauri', () => ({
  importPdfNote: vi.fn(),
  readImportPdfBytes: vi.fn(),
  updateNote: vi.fn(),
  getNote: vi.fn(),
  listNoteAttachments: vi.fn(),
  listNotes: vi.fn(),
  listNotebooks: vi.fn(),
  listTags: vi.fn(),
  searchNotes: vi.fn(),
  trashNote: vi.fn(),
}));
vi.mock('./sync', () => ({ useSyncStore: () => ({ refreshStatus: vi.fn() }) }));

function note(id: string): Note {
  return {
    id, title: id, contentHtml: '', contentPlain: '', excerpt: '', editorMode: 'wysiwyg',
    notebookId: null, sourceUrl: null, isPinned: false, isTrashed: false,
    trashedAt: null, deletedAt: null, createdAt: '', updatedAt: '', version: 1,
    dirty: false, tags: [],
  };
}

function deferredNote() {
  let resolve!: (value: Note) => void;
  const promise = new Promise<Note>((done) => { resolve = done; });
  return { promise, resolve };
}

describe('local draft saves', () => {
  beforeEach(() => {
    vi.useFakeTimers();
    vi.resetAllMocks();
    setActivePinia(createPinia());
    vi.mocked(api.getNote).mockImplementation(async (id) => note(id));
    vi.mocked(api.listNoteAttachments).mockResolvedValue([]);
    vi.mocked(api.updateNote).mockImplementation(async (draft) => ({
      ...note(draft.id), ...draft,
    }));
  });

  afterEach(() => vi.useRealTimers());

  it('retains the draft after autosave and navigation fail, then retries it', async () => {
    const store = useNotesStore();
    store.activeNote = note('a');
    store.updateActiveNoteDraft({ contentHtml: '<p>修改內容</p>' });
    const failure = new Error('disk full');
    vi.mocked(api.updateNote).mockRejectedValueOnce(failure).mockRejectedValueOnce(failure);

    await vi.advanceTimersByTimeAsync(500);
    expect(store.saveState).toBe('error');
    await expect(store.selectNote('b')).rejects.toThrow('disk full');
    expect(api.getNote).not.toHaveBeenCalled();
    expect(store.activeNote.contentPlain).toBe('修改內容');

    await store.flushPendingSave();
    expect(api.updateNote).toHaveBeenCalledTimes(3);
    expect(api.updateNote).toHaveBeenLastCalledWith(vi.mocked(api.updateNote).mock.calls[0][0]);
    expect(store.saveState).toBe('saved');
    await store.selectNote('b');
    expect(store.activeNote.id).toBe('b');
    expect(api.updateNote).toHaveBeenCalledTimes(3);
  });

  it('serializes edits and waits for the newest write before navigating', async () => {
    const store = useNotesStore();
    store.activeNote = note('a');
    const first = deferredNote();
    const last = deferredNote();
    vi.mocked(api.updateNote).mockReturnValueOnce(first.promise).mockReturnValueOnce(last.promise);

    store.updateActiveNoteDraft({ title: 'first' });
    await vi.advanceTimersByTimeAsync(500);
    const navigation = store.selectNote('b');
    store.updateActiveNoteDraft({ title: 'latest' });
    await vi.advanceTimersByTimeAsync(500);
    expect(api.updateNote).toHaveBeenCalledTimes(1);
    first.resolve({ ...note('a'), title: 'first' });
    await vi.advanceTimersByTimeAsync(0);
    expect(store.activeNote.title).toBe('latest');
    expect(store.saveState).toBe('saving');
    expect(api.getNote).not.toHaveBeenCalled();
    expect(api.updateNote).toHaveBeenLastCalledWith(expect.objectContaining({ id: 'a', title: 'latest' }));

    last.resolve({ ...note('a'), title: 'latest' });
    await navigation;
    expect(api.updateNote).toHaveBeenCalledTimes(2);
    expect(store.activeNote.id).toBe('b');
    expect(store.saveState).toBe('saved');
  });

  it('keeps edits made while a remote refresh is reading the active note', async () => {
    const store = useNotesStore();
    store.activeNote = note('a');
    vi.mocked(api.listNotes).mockResolvedValue([]);
    vi.mocked(api.listNotebooks).mockResolvedValue([]);
    vi.mocked(api.listTags).mockResolvedValue([]);
    const remote = deferredNote();
    vi.mocked(api.getNote).mockReturnValueOnce(remote.promise);
    const refresh = store.reloadAfterRemoteSync();
    await vi.advanceTimersByTimeAsync(0);
    expect(api.getNote).toHaveBeenCalledWith('a');
    store.updateActiveNoteDraft({ title: 'local edit' });
    remote.resolve(note('a'));
    await refresh;
    expect(store.activeNote.title).toBe('local edit');
    expect(store.saveState).toBe('dirty');
    await store.flushPendingSave();
    expect(store.activeNote.title).toBe('local edit');
  });

  it('saves edits typed while the next note is loading before switching', async () => {
    const store = useNotesStore();
    store.activeNote = note('a');
    const next = deferredNote();
    vi.mocked(api.getNote).mockReturnValueOnce(next.promise);
    const navigation = store.selectNote('b');
    await vi.advanceTimersByTimeAsync(0);
    store.updateActiveNoteDraft({ title: 'late edit' });
    next.resolve(note('b'));
    await navigation;
    expect(api.updateNote).toHaveBeenCalledWith(expect.objectContaining({ id: 'a', title: 'late edit' }));
    expect(store.activeNote.id).toBe('b');
  });
});

it('imports the original PDF by default without decoding its text layer', async () => {
  setActivePinia(createPinia());
  vi.mocked(api.importPdfNote).mockResolvedValue(note('pdf'));
  vi.mocked(api.listNotes).mockResolvedValue([]);
  vi.mocked(api.listNotebooks).mockResolvedValue([]);
  vi.mocked(api.listTags).mockResolvedValue([]);
  vi.mocked(api.listNoteAttachments).mockResolvedValue([]);
  const result = await useNotesStore().importFromPaths(['/資料/[File].pdf']);
  expect(result).toMatchObject({ notesImported: 1, attachmentsImported: 1 });
  expect(api.importPdfNote).toHaveBeenCalledWith('/資料/[File].pdf', expect.objectContaining({
    title: '[File]', contentHtml: undefined,
  }));
  expect(api.readImportPdfBytes).not.toHaveBeenCalled();
});

it('keeps the open note when moving a different search result to the trash', async () => {
  setActivePinia(createPinia());
  const store = useNotesStore();
  store.activeNote = note('open');
  store.searchQuery = 'query';
  const remainingHit = {
    noteId: 'remaining',
    notebookId: null,
    title: 'Remaining',
    snippet: 'query',
    updatedAt: '',
    isPinned: false,
    isTrashed: false,
  };
  store.searchHits = [{ ...remainingHit, noteId: 'remove' }, remainingHit];
  vi.mocked(api.trashNote).mockResolvedValue(undefined);
  vi.mocked(api.listNotes).mockResolvedValue([]);
  vi.mocked(api.listNotebooks).mockResolvedValue([]);
  vi.mocked(api.listTags).mockResolvedValue([]);
  vi.mocked(api.searchNotes).mockResolvedValue([remainingHit]);

  await store.batchTrashNotes(['remove']);

  expect(api.trashNote).toHaveBeenCalledWith('remove');
  expect(store.searchHits).toEqual([remainingHit]);
  expect(store.activeNote.id).toBe('open');
});
