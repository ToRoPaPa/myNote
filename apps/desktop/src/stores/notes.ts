import { computed, ref } from 'vue';
import { defineStore } from 'pinia';
import type {
  AttachmentWithUrl,
  CleanupReport,
  EditorMode,
  Note,
  Notebook,
  NoteFilter,
  NoteListItem,
  NoteRevision,
  SearchHit,
  Tag,
  UpdateNoteInput,
} from '@mynote/shared';
import * as api from '@/api/tauri';
import { htmlToPlainText, normalizeMediaUrlsForStorage } from '@/utils/content';
import {
  importNotesFromFiles,
  parseImportFilePaths,
  type ImportSelectionResult,
} from '@/utils/io';
import { extractClippedPage, rewriteImageUrls, type ClipMode } from '@/utils/webclipper';
import { extractPdfContent } from '@/utils/pdf';
import { useSyncStore } from './sync';

export type SidebarView =
  | { kind: 'all' }
  | { kind: 'pinned' }
  | { kind: 'unassigned' }
  | { kind: 'trash' }
  | { kind: 'notebook'; id: string }
  | { kind: 'tag'; id: string };

export interface NotebookTreeNode {
  notebook: Notebook;
  children: NotebookTreeNode[];
}

export type SaveState = 'saved' | 'dirty' | 'saving' | 'error';

export interface ImportSummary {
  notesImported: number;
  notebooksImported: number;
  attachmentsImported: number;
  skippedDuplicates?: number;
}

export const useNotesStore = defineStore('notes', () => {
  const notebooks = ref<Notebook[]>([]);
  const tags = ref<Tag[]>([]);
  const notes = ref<NoteListItem[]>([]);
  const activeNote = ref<Note | null>(null);
  const activeAttachments = ref<AttachmentWithUrl[]>([]);
  const activeView = ref<SidebarView>({ kind: 'all' });

  const searchQuery = ref('');
  const searchHits = ref<SearchHit[]>([]);
  const isSearching = ref(false);

  const saveState = ref<SaveState>('saved');
  const isLoading = ref(false);
  const runtimeError = ref<string | null>(null);

  let saveTimer: ReturnType<typeof setTimeout> | null = null;
  let searchTimer: ReturnType<typeof setTimeout> | null = null;
  let pendingDraft: UpdateNoteInput | null = null;
  let saving: Promise<void> | null = null;

  const isTrashView = computed(() => activeView.value.kind === 'trash');

  function refreshSyncPending() {
    void useSyncStore().refreshStatus();
  }

  const notebookTree = computed<NotebookTreeNode[]>(() => {
    const byParent = new Map<string | null, Notebook[]>();
    for (const nb of notebooks.value) {
      const key = nb.parentId ?? null;
      const list = byParent.get(key) ?? [];
      list.push(nb);
      byParent.set(key, list);
    }

    const build = (parentId: string | null, visited: Set<string>): NotebookTreeNode[] => {
      const children = byParent.get(parentId) ?? [];
      return children
        .filter((nb) => !visited.has(nb.id))
        .map((nb) => {
          const nextVisited = new Set(visited);
          nextVisited.add(nb.id);
          return {
            notebook: nb,
            children: build(nb.id, nextVisited),
          };
        });
    };

    return build(null, new Set());
  });

  const flatNotebookOptions = computed(() => {
    const out: Array<{ id: string; label: string }> = [];
    const walk = (nodes: NotebookTreeNode[], depth: number) => {
      for (const node of nodes) {
        const prefix = depth > 0 ? `${'　'.repeat(depth)}└ ` : '';
        out.push({ id: node.notebook.id, label: `${prefix}${node.notebook.name}` });
        walk(node.children, depth + 1);
      }
    };
    walk(notebookTree.value, 0);
    return out;
  });

  const activeViewTitle = computed(() => {
    switch (activeView.value.kind) {
      case 'all':
        return '全部筆記';
      case 'pinned':
        return '已釘選筆記';
      case 'unassigned':
        return '未分類筆記';
      case 'trash':
        return '垃圾桶';
      case 'notebook': {
        const id = activeView.value.id;
        return notebooks.value.find((n) => n.id === id)?.name ?? '筆記本';
      }
      case 'tag': {
        const id = activeView.value.id;
        const t = tags.value.find((tag) => tag.id === id);
        return t ? `# ${t.name}` : '標籤';
      }
    }
  });

  function buildFilter(view: SidebarView): NoteFilter {
    switch (view.kind) {
      case 'all':
        return {};
      case 'pinned':
        return { pinnedOnly: true };
      case 'unassigned':
        return { unassignedOnly: true };
      case 'trash':
        return { trashedOnly: true };
      case 'notebook':
        return { notebookId: view.id };
      case 'tag':
        return { tagId: view.id };
    }
  }

  async function refreshMetadata() {
    const [nbList, tagList] = await Promise.all([api.listNotebooks(), api.listTags()]);
    notebooks.value = nbList;
    tags.value = tagList;
  }

  async function refreshNoteList() {
    notes.value = await api.listNotes(buildFilter(activeView.value));
  }

  async function refreshAfterOcr() {
    await Promise.all([refreshMetadata(), refreshNoteList(), refreshActiveSearch()]);
    refreshSyncPending();
  }

  async function loadActiveAttachments(noteId: string | null) {
    if (!noteId) {
      activeAttachments.value = [];
      return;
    }
    const list = await api.listNoteAttachments(noteId);
    if (activeNote.value?.id !== noteId) return;
    activeAttachments.value = list;

    if (list.some((att) => att.syncStatus === 'remote')) {
      void api
        .downloadNoteAttachments(noteId)
        .then(async (downloaded) => {
          if (downloaded > 0 && activeNote.value?.id === noteId) {
            const refreshed = await api.listNoteAttachments(noteId);
            if (activeNote.value?.id === noteId) activeAttachments.value = refreshed;
          }
        })
        .catch(() => {});
    }
  }

  async function reloadAfterRemoteSync() {
    await Promise.all([refreshMetadata(), refreshNoteList()]);
    const previous = activeNote.value;
    if (!previous || pendingDraft) return;

    let refreshed: Note | null;
    try {
      refreshed = await api.getNote(previous.id);
    } catch {
      if (activeNote.value !== previous) return;
      refreshed = notes.value.length > 0 ? await api.getNote(notes.value[0].id) : null;
    }
    if (activeNote.value === previous) await setActiveNoteAndLoad(refreshed);
  }

  async function setActiveNoteAndLoad(note: Note | null) {
    // The user can keep typing while the next note is being fetched.
    if (pendingDraft && note?.id === pendingDraft.id) return;
    while (pendingDraft) await flushPendingSave();
    activeNote.value = note;
    await loadActiveAttachments(note?.id ?? null);
  }

  async function bootstrap() {
    isLoading.value = true;
    runtimeError.value = null;
    try {
      await Promise.all([refreshMetadata(), refreshNoteList()]);
      if (notes.value.length > 0) {
        const first = await api.getNote(notes.value[0].id);
        await setActiveNoteAndLoad(first);
      }
    } catch (err) {
      runtimeError.value = err instanceof Error ? err.message : String(err);
    } finally {
      isLoading.value = false;
    }
  }

  async function saveDraft(draft: UpdateNoteInput) {
    saveState.value = 'saving';
    try {
      const updated = await api.updateNote(draft);
      if (pendingDraft === draft) {
        pendingDraft = null;
        if (activeNote.value?.id === updated.id) activeNote.value = updated;
        syncListItemFromNote(updated);
        saveState.value = 'saved';
      }
      refreshSyncPending();
    } catch (err) {
      saveState.value = 'error';
      throw err;
    }
  }

  async function flushPendingSave() {
    if (saveTimer) {
      clearTimeout(saveTimer);
      saveTimer = null;
    }
    while (pendingDraft) {
      if (!saving) {
        saving = saveDraft(pendingDraft).finally(() => {
          saving = null;
        });
      }
      await saving;
    }
  }

  function syncListItemFromNote(note: Note) {
    const idx = notes.value.findIndex((n) => n.id === note.id);
    const listItem: NoteListItem = {
      id: note.id,
      notebookId: note.notebookId,
      title: note.title,
      excerpt: note.excerpt,
      editorMode: note.editorMode,
      sourceUrl: note.sourceUrl,
      isPinned: note.isPinned,
      isTrashed: note.isTrashed,
      trashedAt: note.trashedAt,
      createdAt: note.createdAt,
      updatedAt: note.updatedAt,
      version: note.version,
      dirty: note.dirty,
    };
    if (idx >= 0) {
      notes.value[idx] = listItem;
      notes.value.sort((a, b) => {
        if (a.isPinned !== b.isPinned) return a.isPinned ? -1 : 1;
        return b.updatedAt.localeCompare(a.updatedAt);
      });
    }
  }

  async function selectView(view: SidebarView) {
    await flushPendingSave();
    activeView.value = view;
    if (searchQuery.value) {
      searchQuery.value = '';
      searchHits.value = [];
    }
    await refreshNoteList();
    if (notes.value.length > 0) {
      await setActiveNoteAndLoad(await api.getNote(notes.value[0].id));
    } else {
      await setActiveNoteAndLoad(null);
    }
  }

  async function selectNote(id: string) {
    if (activeNote.value?.id === id) return;
    await flushPendingSave();
    await setActiveNoteAndLoad(await api.getNote(id));
  }

  async function createNewNote(initial?: {
    title?: string;
    contentHtml?: string;
    contentPlain?: string;
    editorMode?: EditorMode;
    sourceUrl?: string | null;
  }) {
    await flushPendingSave();
    if (activeView.value.kind === 'trash') {
      activeView.value = { kind: 'all' };
    }
    const notebookId =
      activeView.value.kind === 'notebook' ? activeView.value.id : null;
    const tagIds = activeView.value.kind === 'tag' ? [activeView.value.id] : [];

    const created = await api.createNote({
      notebookId,
      title: initial?.title ?? '',
      contentHtml: initial?.contentHtml ?? '',
      contentPlain: initial?.contentPlain ?? '',
      editorMode: initial?.editorMode ?? 'wysiwyg',
      sourceUrl: initial?.sourceUrl ?? null,
      tagIds,
    });
    await Promise.all([refreshNoteList(), refreshMetadata()]);
    await setActiveNoteAndLoad(created);
    refreshSyncPending();
    return created;
  }

  function updateActiveNoteDraft(patch: {
    title?: string;
    contentHtml?: string;
    editorMode?: EditorMode;
  }) {
    if (!activeNote.value) return;

    const nextTitle = patch.title ?? activeNote.value.title;
    const nextHtml =
      patch.contentHtml !== undefined
        ? normalizeMediaUrlsForStorage(patch.contentHtml)
        : activeNote.value.contentHtml;
    const nextMode = patch.editorMode ?? activeNote.value.editorMode;
    const nextPlain =
      patch.contentHtml !== undefined
        ? htmlToPlainText(nextHtml)
        : activeNote.value.contentPlain;

    activeNote.value = {
      ...activeNote.value,
      title: nextTitle,
      contentHtml: nextHtml,
      contentPlain: nextPlain,
      editorMode: nextMode,
      excerpt: nextPlain.slice(0, 160),
      updatedAt: new Date().toISOString(),
    };

    syncListItemFromNote(activeNote.value);

    pendingDraft = {
      id: activeNote.value.id,
      title: nextTitle,
      contentHtml: nextHtml,
      contentPlain: nextPlain,
      editorMode: nextMode,
    };

    saveState.value = 'dirty';
    if (saveTimer) clearTimeout(saveTimer);
    saveTimer = setTimeout(() => {
      // The editor exposes the retained draft and retry action through saveState.
      void flushPendingSave().catch(() => {});
    }, 500);
  }

  async function togglePinActiveNote() {
    if (!activeNote.value) return;
    await flushPendingSave();
    const updated = await api.updateNote({
      id: activeNote.value.id,
      isPinned: !activeNote.value.isPinned,
    });
    activeNote.value = updated;
    await refreshNoteList();
    refreshSyncPending();
  }

  async function moveActiveNoteToNotebook(notebookId: string | null) {
    if (!activeNote.value) return;
    await flushPendingSave();
    const updated = await api.updateNote({
      id: activeNote.value.id,
      notebookId,
    });
    activeNote.value = updated;
    await Promise.all([refreshNoteList(), refreshMetadata()]);
    refreshSyncPending();
  }

  async function trashActiveNote() {
    if (!activeNote.value) return;
    const id = activeNote.value.id;
    await flushPendingSave();
    await api.trashNote(id);
    await Promise.all([refreshNoteList(), refreshMetadata()]);
    await setActiveNoteAndLoad(
      notes.value.length > 0 ? await api.getNote(notes.value[0].id) : null,
    );
    refreshSyncPending();
  }

  async function restoreActiveNote() {
    if (!activeNote.value) return;
    const id = activeNote.value.id;
    await api.restoreNote(id);
    await Promise.all([refreshNoteList(), refreshMetadata()]);
    await setActiveNoteAndLoad(
      notes.value.length > 0 ? await api.getNote(notes.value[0].id) : null,
    );
    refreshSyncPending();
  }

  async function deleteActiveNotePermanently() {
    if (!activeNote.value) return;
    const id = activeNote.value.id;
    await api.deleteNotePermanently(id);
    await Promise.all([refreshNoteList(), refreshMetadata()]);
    await setActiveNoteAndLoad(
      notes.value.length > 0 ? await api.getNote(notes.value[0].id) : null,
    );
    refreshSyncPending();
  }

  async function refreshActiveSearch() {
    const trimmed = searchQuery.value.trim();
    if (!trimmed) {
      searchHits.value = [];
      return;
    }
    searchHits.value = await api.searchNotes(trimmed, {
      includeTrashed: activeView.value.kind === 'trash',
      notebookId:
        activeView.value.kind === 'notebook' ? activeView.value.id : null,
      limit: 100,
    });
  }

  async function reconcileActiveNoteAfterBatch(
    affectedIds: Set<string>,
    forceReselectIfAffected = false,
  ) {
    const currentId = activeNote.value?.id;
    const nextFallbackId = searchQuery.value.trim()
      ? searchHits.value[0]?.noteId
      : notes.value[0]?.id;

    if (!currentId) {
      if (nextFallbackId) {
        await setActiveNoteAndLoad(await api.getNote(nextFallbackId));
      }
      return;
    }

    const stillVisible = searchQuery.value.trim()
      ? searchHits.value.some((h) => h.noteId === currentId)
      : notes.value.some((n) => n.id === currentId);

    if (!stillVisible || (forceReselectIfAffected && affectedIds.has(currentId))) {
      await setActiveNoteAndLoad(
        nextFallbackId ? await api.getNote(nextFallbackId) : null,
      );
      return;
    }

    if (affectedIds.has(currentId)) {
      activeNote.value = await api.getNote(currentId);
    }
  }

  async function batchMoveNotesToNotebook(
    noteIds: string[],
    notebookId: string | null,
  ): Promise<number> {
    const uniqueIds = Array.from(new Set(noteIds));
    if (uniqueIds.length === 0) return 0;
    await flushPendingSave();
    for (const id of uniqueIds) {
      await api.updateNote({ id, notebookId });
    }
    await Promise.all([refreshNoteList(), refreshMetadata(), refreshActiveSearch()]);
    await reconcileActiveNoteAfterBatch(new Set(uniqueIds), false);
    refreshSyncPending();
    return uniqueIds.length;
  }

  async function batchAddTagToNotes(
    noteIds: string[],
    rawTagName: string,
  ): Promise<{ count: number; tagName: string }> {
    const uniqueIds = Array.from(new Set(noteIds));
    const trimmed = rawTagName.trim().replace(/^#/, '');
    if (uniqueIds.length === 0 || !trimmed) {
      return { count: 0, tagName: trimmed };
    }
    await flushPendingSave();

    let tag = tags.value.find(
      (t) => t.name.toLowerCase() === trimmed.toLowerCase(),
    );
    if (!tag) {
      tag = await createTag(trimmed);
    }

    let updatedCount = 0;
    for (const id of uniqueIds) {
      const note = await api.getNote(id);
      const nextTagIds = new Set(note.tags.map((t) => t.id));
      if (!nextTagIds.has(tag.id)) {
        nextTagIds.add(tag.id);
        await api.setNoteTags(id, Array.from(nextTagIds));
      }
      updatedCount += 1;
    }

    await Promise.all([refreshMetadata(), refreshNoteList(), refreshActiveSearch()]);
    await reconcileActiveNoteAfterBatch(new Set(uniqueIds), false);
    refreshSyncPending();
    return { count: updatedCount, tagName: tag.name };
  }

  async function batchMergeNotes(noteIds: string[], keepOriginals: boolean) {
    await flushPendingSave();
    const note = await api.mergeNotes(noteIds, keepOriginals);
    refreshSyncPending();
    try {
      await Promise.all([
        refreshNoteList(),
        refreshMetadata(),
        refreshActiveSearch(),
        setActiveNoteAndLoad(note),
      ]);
    } catch (err) {
      runtimeError.value = err instanceof Error ? err.message : String(err);
    }
    return note;
  }

  async function batchTrashNotes(noteIds: string[]): Promise<number> {
    const uniqueIds = Array.from(new Set(noteIds));
    if (uniqueIds.length === 0) return 0;
    await flushPendingSave();
    for (const id of uniqueIds) {
      await api.trashNote(id);
    }
    await Promise.all([refreshNoteList(), refreshMetadata(), refreshActiveSearch()]);
    if (!activeNote.value || uniqueIds.includes(activeNote.value.id)) {
      await reconcileActiveNoteAfterBatch(new Set(uniqueIds), true);
    }
    refreshSyncPending();
    return uniqueIds.length;
  }

  async function batchRestoreNotes(noteIds: string[]): Promise<number> {
    const uniqueIds = Array.from(new Set(noteIds));
    if (uniqueIds.length === 0) return 0;
    await flushPendingSave();
    for (const id of uniqueIds) {
      await api.restoreNote(id);
    }
    await Promise.all([refreshNoteList(), refreshMetadata(), refreshActiveSearch()]);
    await reconcileActiveNoteAfterBatch(new Set(uniqueIds), true);
    refreshSyncPending();
    return uniqueIds.length;
  }

  async function batchDeleteNotesPermanently(noteIds: string[]): Promise<number> {
    const uniqueIds = Array.from(new Set(noteIds));
    if (uniqueIds.length === 0) return 0;
    await flushPendingSave();
    for (const id of uniqueIds) {
      await api.deleteNotePermanently(id);
    }
    await Promise.all([refreshNoteList(), refreshMetadata(), refreshActiveSearch()]);
    await reconcileActiveNoteAfterBatch(new Set(uniqueIds), true);
    refreshSyncPending();
    return uniqueIds.length;
  }

  async function createNotebook(name: string, parentId: string | null = null) {
    const created = await api.createNotebook({ name, parentId });
    await refreshMetadata();
    refreshSyncPending();
    return created;
  }

  async function renameNotebook(id: string, name: string) {
    const updated = await api.updateNotebook({ id, name });
    await refreshMetadata();
    refreshSyncPending();
    return updated;
  }

  async function deleteNotebook(id: string) {
    await api.deleteNotebook(id);
    if (activeView.value.kind === 'notebook' && activeView.value.id === id) {
      activeView.value = { kind: 'all' };
    }
    await Promise.all([refreshMetadata(), refreshNoteList()]);
    if (activeNote.value) {
      activeNote.value = await api.getNote(activeNote.value.id);
    }
    refreshSyncPending();
  }

  async function createTag(name: string) {
    const created = await api.createTag({ name });
    await refreshMetadata();
    refreshSyncPending();
    return created;
  }

  async function deleteTag(id: string) {
    await api.deleteTag(id);
    if (activeView.value.kind === 'tag' && activeView.value.id === id) {
      activeView.value = { kind: 'all' };
    }
    await Promise.all([refreshMetadata(), refreshNoteList()]);
    if (activeNote.value) {
      activeNote.value = await api.getNote(activeNote.value.id);
    }
    refreshSyncPending();
  }

  async function setActiveNoteTags(tagIds: string[]) {
    if (!activeNote.value) return;
    await flushPendingSave();
    activeNote.value = await api.setNoteTags(activeNote.value.id, tagIds);
    await refreshMetadata();
    refreshSyncPending();
  }

  async function attachOrCreateTagOnActiveNote(rawName: string) {
    if (!activeNote.value) return;
    const trimmed = rawName.trim().replace(/^#/, '');
    if (!trimmed) return;

    let existing = tags.value.find(
      (t) => t.name.toLowerCase() === trimmed.toLowerCase(),
    );
    if (!existing) {
      existing = await createTag(trimmed);
    }
    const currentIds = new Set(activeNote.value.tags.map((t) => t.id));
    if (!currentIds.has(existing.id)) {
      currentIds.add(existing.id);
      await setActiveNoteTags(Array.from(currentIds));
    }
  }

  async function createRevisionSnapshot() {
    if (!activeNote.value) return null;
    await flushPendingSave();
    return api.createNoteRevision(activeNote.value.id);
  }

  async function fetchRevisions(noteId: string): Promise<NoteRevision[]> {
    return api.listNoteRevisions(noteId);
  }

  async function restoreRevision(rev: NoteRevision) {
    if (!activeNote.value || activeNote.value.id !== rev.noteId) return;
    await flushPendingSave();
    await api.createNoteRevision(activeNote.value.id);
    const updated = await api.updateNote({
      id: activeNote.value.id,
      title: rev.title,
      contentHtml: rev.contentHtml,
      contentPlain: htmlToPlainText(rev.contentHtml),
    });
    activeNote.value = updated;
    syncListItemFromNote(updated);
    saveState.value = 'saved';
    refreshSyncPending();
  }

  function setSearchQuery(query: string) {
    searchQuery.value = query;
    if (searchTimer) clearTimeout(searchTimer);

    const trimmed = query.trim();
    if (!trimmed) {
      searchHits.value = [];
      isSearching.value = false;
      return;
    }

    isSearching.value = true;
    searchTimer = setTimeout(async () => {
      try {
        searchHits.value = await api.searchNotes(trimmed, {
          includeTrashed: activeView.value.kind === 'trash',
          notebookId:
            activeView.value.kind === 'notebook' ? activeView.value.id : null,
          limit: 100,
        });
      } finally {
        isSearching.value = false;
      }
    }, 180);
  }

  async function uploadAttachmentBytes(
    noteId: string,
    filename: string,
    bytes: Uint8Array,
    mimeType?: string,
  ): Promise<AttachmentWithUrl> {
    const created = await api.saveAttachmentBytes(noteId, filename, bytes, mimeType);
    if (activeNote.value?.id === noteId) await loadActiveAttachments(noteId);
    refreshSyncPending();
    return created;
  }

  async function uploadAttachmentFromPath(
    filePath: string,
  ): Promise<AttachmentWithUrl | null> {
    if (!activeNote.value) return null;
    const created = await api.saveAttachmentFromPath(activeNote.value.id, filePath);
    await loadActiveAttachments(activeNote.value.id);
    refreshSyncPending();
    return created;
  }

  async function removeAttachment(id: string) {
    if (!activeNote.value) return;
    await api.deleteAttachment(id);
    await loadActiveAttachments(activeNote.value.id);
    refreshSyncPending();
  }

  async function runOrphanAttachmentCleanup(): Promise<CleanupReport> {
    return api.cleanupOrphanAttachments();
  }

  async function clipWebPage(
    url: string,
    mode: ClipMode,
    localizeImages: boolean,
  ): Promise<{ note: Note; localizedCount: number; totalImages: number }> {
    const fetched = await api.fetchWebPage(url);
    const extracted = extractClippedPage(fetched.html, fetched.finalUrl, mode);

    const created = await createNewNote({
      title: extracted.title,
      contentHtml: extracted.contentHtml,
      contentPlain: htmlToPlainText(extracted.contentHtml),
      editorMode: 'wysiwyg',
      sourceUrl: fetched.finalUrl,
    });

    let localizedCount = 0;
    if (localizeImages && extracted.imageUrls.length > 0) {
      const localized = await api.localizeRemoteImages(
        created.id,
        extracted.imageUrls,
        fetched.finalUrl,
      );
      localizedCount = localized.length;
      if (localized.length > 0) {
        const urlMap: Record<string, string> = {};
        for (const item of localized) {
          urlMap[item.originalUrl] = item.attachment.mediaUrl;
        }
        const rewrittenHtml = rewriteImageUrls(extracted.contentHtml, urlMap);
        const updated = await api.updateNote({
          id: created.id,
          contentHtml: rewrittenHtml,
          contentPlain: htmlToPlainText(rewrittenHtml),
        });
        syncListItemFromNote(updated);
        await setActiveNoteAndLoad(updated);
        refreshSyncPending();
        return {
          note: updated,
          localizedCount,
          totalImages: extracted.imageUrls.length,
        };
      }
    }

    refreshSyncPending();
    return {
      note: created,
      localizedCount,
      totalImages: extracted.imageUrls.length,
    };
  }

  async function ensureNotebookByPath(
    pathStr: string,
  ): Promise<{ id: string | null; createdCount: number }> {
    const segments = pathStr
      .split(/[/\\]+/)
      .map((s) => s.trim())
      .filter(Boolean);
    if (segments.length === 0) return { id: null, createdCount: 0 };

    let parentId: string | null = null;
    let createdCount = 0;
    for (const seg of segments) {
      const existing = notebooks.value.find(
        (nb) =>
          (nb.parentId ?? null) === parentId &&
          nb.name.trim().toLowerCase() === seg.toLowerCase(),
      );
      if (existing) {
        parentId = existing.id;
      } else {
        const created = await api.createNotebook({ name: seg, parentId });
        notebooks.value.push(created);
        parentId = created.id;
        createdCount += 1;
      }
    }
    return { id: parentId, createdCount };
  }

  function resolveRelativeImagePath(sourceFilePath: string, rawSrc: string): string | null {
    const cleanSrc = rawSrc.trim().split(/[?#]/)[0];
    if (
      !cleanSrc ||
      /^(?:https?:|data:|blob:|mynote-media:|file:)/i.test(cleanSrc)
    ) {
      return null;
    }
    let decoded = cleanSrc;
    try {
      decoded = decodeURIComponent(cleanSrc);
    } catch {
      // Keep original if percent-encoding is malformed
    }
    if (/^[a-zA-Z]:[/\\]/.test(decoded) || decoded.startsWith('/')) {
      return decoded;
    }

    const sep = sourceFilePath.includes('\\') && !sourceFilePath.includes('/') ? '\\' : '/';
    const baseParts = sourceFilePath.split(/[/\\]/);
    baseParts.pop(); // remove filename
    for (const part of decoded.split(/[/\\]/)) {
      if (!part || part === '.') continue;
      if (part === '..') {
        if (baseParts.length > 0) baseParts.pop();
      } else {
        baseParts.push(part);
      }
    }
    return baseParts.join(sep);
  }

  async function importFromSelection(
    selection: ImportSelectionResult,
    extractPdfText: boolean,
  ): Promise<ImportSummary> {
    if (
      selection.upnxPaths.length === 0 &&
      selection.enexPaths.length === 0 &&
      selection.pdfPaths.length === 0 &&
      selection.imagePaths.length === 0 &&
      selection.notes.length === 0
    ) {
      return {
        notesImported: 0,
        notebooksImported: 0,
        attachmentsImported: 0,
        skippedDuplicates: 0,
      };
    }

    await flushPendingSave();
    const defaultNotebookId =
      activeView.value.kind === 'notebook' ? activeView.value.id : null;
    let lastCreated: Note | null = null;
    let notesImported = 0;
    let notebooksImported = 0;
    let attachmentsImported = 0;
    let skippedDuplicates = 0;

    try {
      for (const upnxPath of selection.upnxPaths) {
        const report = await api.importUpnxBackup(upnxPath);
        notesImported += report.notesImported;
        notebooksImported += report.notebooksImported;
        attachmentsImported += report.attachmentsImported;
      }

      const useEnexFilenameAsNotebook =
        defaultNotebookId === null || selection.enexPaths.length > 1;
      for (const enexPath of selection.enexPaths) {
        const report = await api.importEnexFile(
          enexPath,
          defaultNotebookId,
          useEnexFilenameAsNotebook,
        );
        notesImported += report.notesImported;
        notebooksImported += report.notebooksImported;
        attachmentsImported += report.attachmentsImported;
        skippedDuplicates += report.skippedDuplicates;
      }

      for (const pdfPath of selection.pdfPaths) {
        const base = pdfPath.split(/[/\\]/).pop() ?? '匯入的 PDF';
        const fallbackTitle = base.replace(/\.pdf$/i, '') || '匯入的 PDF';
        let title = fallbackTitle;
        let contentHtml: string | undefined;
        if (extractPdfText) {
          const buf = await api.readImportPdfBytes(pdfPath);
          const extracted = await extractPdfContent(new Uint8Array(buf), fallbackTitle);
          title = extracted.title;
          contentHtml = extracted.hasText ? extracted.contentHtml : undefined;
        }
        lastCreated = await api.importPdfNote(pdfPath, {
          notebookId: defaultNotebookId,
          title,
          contentHtml,
          contentPlain: contentHtml && htmlToPlainText(contentHtml),
        });
        notesImported += 1;
        attachmentsImported += 1;
      }

      for (const imagePath of selection.imagePaths) {
        const base = imagePath.split(/[/\\]/).pop() ?? '匯入的圖片';
        const title = base.replace(/\.[^.]+$/, '') || '匯入的圖片';
        const created = await api.createNote({
          notebookId: defaultNotebookId,
          title,
          contentHtml: '',
          contentPlain: base,
          editorMode: 'wysiwyg',
        });
        const saved = await api.saveAttachmentFromPath(created.id, imagePath);
        const escapedAlt = saved.filename
          .replaceAll('&', '&amp;')
          .replaceAll('"', '&quot;')
          .replaceAll('<', '&lt;')
          .replaceAll('>', '&gt;');
        lastCreated = await api.updateNote({
          id: created.id,
          contentHtml: `<p><img src="${saved.mediaUrl}" alt="${escapedAlt}" /></p>`,
          contentPlain: saved.filename,
        });
        notesImported += 1;
        attachmentsImported += 1;
      }

      for (const item of selection.notes) {
        const notebookPath = item.notebookName;
        let targetNotebookId = defaultNotebookId;
        if (notebookPath) {
          const resolved = await ensureNotebookByPath(notebookPath);
          notebooksImported += resolved.createdCount;
          targetNotebookId = resolved.id ?? defaultNotebookId;
        }

        const tagIds: string[] = [];
        if (item.tags && item.tags.length > 0) {
          for (const rawTag of item.tags) {
            const existing = tags.value.find(
              (t) => t.name.toLowerCase() === rawTag.toLowerCase(),
            );
            if (existing) {
              tagIds.push(existing.id);
            } else {
              const createdTag = await createTag(rawTag);
              tagIds.push(createdTag.id);
            }
          }
        }

        let created = await api.createNote({
          notebookId: targetNotebookId,
          title: item.title,
          contentHtml: item.contentHtml,
          contentPlain: item.contentPlain,
          editorMode: item.editorMode,
          sourceUrl: item.sourceUrl ?? null,
          isPinned: item.isPinned,
          createdAt: item.createdAt,
          updatedAt: item.updatedAt,
          tagIds,
        });
        notesImported += 1;

        let html = item.contentHtml;
        let htmlModified = false;

        if (item.sourceFilePath) {
          const doc = new DOMParser().parseFromString(html, 'text/html');
          const imgUrlsToReplace = new Map<string, string>();
          for (const img of Array.from(doc.querySelectorAll('img'))) {
            const rawSrc = img.getAttribute('src');
            if (!rawSrc || imgUrlsToReplace.has(rawSrc)) continue;
            const absPath = resolveRelativeImagePath(item.sourceFilePath, rawSrc);
            if (!absPath) continue;
            try {
              const saved = await api.saveAttachmentFromPath(created.id, absPath);
              imgUrlsToReplace.set(rawSrc, saved.mediaUrl);
              attachmentsImported += 1;
            } catch {
              // Skip missing relative images gracefully
            }
          }
          for (const [oldSrc, mediaUrl] of imgUrlsToReplace) {
            html = html.replaceAll(oldSrc, mediaUrl);
            htmlModified = true;
          }
        }

        if (htmlModified) {
          created = await api.updateNote({
            id: created.id,
            contentHtml: html,
            contentPlain: htmlToPlainText(html),
            updatedAt: item.updatedAt,
          });
        }

        lastCreated = created;
      }

      if (lastCreated) {
        await Promise.all([refreshNoteList(), refreshMetadata()]);
        await setActiveNoteAndLoad(lastCreated);
      } else if (
        (selection.upnxPaths.length > 0 || selection.enexPaths.length > 0)
      ) {
        await Promise.all([refreshNoteList(), refreshMetadata()]);
        if (notes.value.length > 0) {
          await selectNote(notes.value[0].id);
        }
      }
      return {
        notesImported,
        notebooksImported,
        attachmentsImported,
        skippedDuplicates,
      };
    } finally {
      await Promise.all([refreshNoteList(), refreshMetadata()]);
      refreshSyncPending();
    }
  }

  async function importFromPaths(paths: string[], extractPdfText = false): Promise<ImportSummary> {
    const selection = await parseImportFilePaths(paths);
    return importFromSelection(selection, extractPdfText);
  }

  async function importFilesToNotes(extractPdfText = false): Promise<ImportSummary> {
    const selection = await importNotesFromFiles();
    return importFromSelection(selection, extractPdfText);
  }

  return {
    notebooks,
    tags,
    notes,
    activeNote,
    activeAttachments,
    activeView,
    searchQuery,
    searchHits,
    isSearching,
    saveState,
    isLoading,
    runtimeError,
    isTrashView,
    notebookTree,
    flatNotebookOptions,
    activeViewTitle,
    bootstrap,
    flushPendingSave,
    reloadAfterRemoteSync,
    refreshAfterOcr,
    selectView,
    selectNote,
    createNewNote,
    updateActiveNoteDraft,
    togglePinActiveNote,
    moveActiveNoteToNotebook,
    trashActiveNote,
    restoreActiveNote,
    deleteActiveNotePermanently,
    batchMoveNotesToNotebook,
    batchAddTagToNotes,
    batchTrashNotes,
    batchMergeNotes,
    batchRestoreNotes,
    batchDeleteNotesPermanently,
    createNotebook,
    renameNotebook,
    deleteNotebook,
    createTag,
    deleteTag,
    setActiveNoteTags,
    attachOrCreateTagOnActiveNote,
    createRevisionSnapshot,
    fetchRevisions,
    restoreRevision,
    setSearchQuery,
    uploadAttachmentBytes,
    uploadAttachmentFromPath,
    removeAttachment,
    runOrphanAttachmentCleanup,
    clipWebPage,
    importFromPaths,
    importFilesToNotes,
  };
});
