import { invoke, type InvokeArgs, type InvokeOptions } from '@tauri-apps/api/core';
import { formatErrorMessage } from '@/utils/content';
import type {
  AppPreferences,
  AppStatus,
  AttachmentWithUrl,
  CleanupReport,
  CreateNoteInput,
  CreateNotebookInput,
  CreateTagInput,
  DetectedUpnoteBackup,
  EnexImportReport,
  FetchedWebPage,
  GoogleOAuthConfigStatus,
  GoogleOAuthConnectResult,
  LocalizedImageResult,
  Note,
  Notebook,
  NoteFilter,
  NoteListItem,
  NoteRevision,
  SearchHit,
  SyncRunSummary,
  SyncStatus,
  Tag,
  UpdateAppPreferencesInput,
  UpdateCheckResult,
  UpdateNoteInput,
  UpdateNotebookInput,
  UpdateTagInput,
  UpnxImportReport,
  VaultSetupResult,
} from '@mynote/shared';

async function invokeCmd<T>(
  cmd: string,
  args?: InvokeArgs,
  options?: InvokeOptions,
): Promise<T> {
  try {
    return await invoke<T>(cmd, args, options);
  } catch (err) {
    throw new Error(formatErrorMessage(err));
  }
}

export function getAppStatus(): Promise<AppStatus> {
  return invokeCmd('get_app_status');
}

export function listNotebooks(): Promise<Notebook[]> {
  return invokeCmd('list_notebooks');
}

export function createNotebook(input: CreateNotebookInput): Promise<Notebook> {
  return invokeCmd('create_notebook', { input });
}

export function updateNotebook(input: UpdateNotebookInput): Promise<Notebook> {
  return invokeCmd('update_notebook', { input });
}

export function deleteNotebook(id: string): Promise<void> {
  return invokeCmd('delete_notebook', { id });
}

export function listNotes(filter: NoteFilter = {}): Promise<NoteListItem[]> {
  return invokeCmd('list_notes', { filter });
}

export function getNote(id: string): Promise<Note> {
  return invokeCmd('get_note', { id });
}

export function createNote(input: CreateNoteInput = {}): Promise<Note> {
  return invokeCmd('create_note', { input });
}

export function mergeNotes(noteIds: string[], keepOriginals: boolean): Promise<Note> {
  return invokeCmd('merge_notes', { noteIds, keepOriginals });
}

export function updateNote(input: UpdateNoteInput): Promise<Note> {
  return invokeCmd('update_note', { input });
}

export function trashNote(id: string): Promise<void> {
  return invokeCmd('trash_note', { id });
}

export function restoreNote(id: string): Promise<void> {
  return invokeCmd('restore_note', { id });
}

export function deleteNotePermanently(id: string): Promise<void> {
  return invokeCmd('delete_note_permanently', { id });
}

export function listTags(): Promise<Tag[]> {
  return invokeCmd('list_tags');
}

export function createTag(input: CreateTagInput): Promise<Tag> {
  return invokeCmd('create_tag', { input });
}

export function renameTag(input: UpdateTagInput): Promise<Tag> {
  return invokeCmd('rename_tag', { input });
}

export function deleteTag(id: string): Promise<void> {
  return invokeCmd('delete_tag', { id });
}

export function setNoteTags(noteId: string, tagIds: string[]): Promise<Note> {
  return invokeCmd('set_note_tags', { noteId, tagIds });
}

export function listNoteRevisions(noteId: string): Promise<NoteRevision[]> {
  return invokeCmd('list_note_revisions', { noteId });
}

export function createNoteRevision(noteId: string): Promise<NoteRevision> {
  return invokeCmd('create_note_revision', { noteId });
}

export function searchNotes(
  query: string,
  options: { includeTrashed?: boolean; notebookId?: string | null; limit?: number } = {},
): Promise<SearchHit[]> {
  return invokeCmd('search_notes', {
    query,
    includeTrashed: options.includeTrashed ?? false,
    notebookId: options.notebookId ?? null,
    limit: options.limit ?? 50,
  });
}

export function readClipboardImage(): Promise<ArrayBuffer> {
  return invokeCmd('read_clipboard_image');
}

export function saveAttachmentBytes(
  noteId: string,
  filename: string,
  data: Uint8Array,
  mimeType?: string,
): Promise<AttachmentWithUrl> {
  return invokeCmd('save_attachment_bytes', {
    noteId,
    filename,
    mimeType: mimeType ?? null,
    data: Array.from(data),
  });
}

export function saveAttachmentFromPath(
  noteId: string,
  filePath: string,
): Promise<AttachmentWithUrl> {
  return invokeCmd('save_attachment_from_path', { noteId, filePath });
}

export function listNoteAttachments(noteId: string): Promise<AttachmentWithUrl[]> {
  return invokeCmd('list_note_attachments', { noteId });
}

export function deleteAttachment(id: string): Promise<void> {
  return invokeCmd('delete_attachment', { id });
}

export function exportAttachmentToPath(id: string, targetPath: string): Promise<void> {
  return invokeCmd('export_attachment_to_path', { id, targetPath });
}

export function cleanupOrphanAttachments(): Promise<CleanupReport> {
  return invokeCmd('cleanup_orphan_attachments');
}

export function fetchWebPage(url: string): Promise<FetchedWebPage> {
  return invokeCmd('fetch_web_page', { url });
}

export function localizeRemoteImages(
  noteId: string,
  urls: string[],
  referer?: string,
): Promise<LocalizedImageResult[]> {
  return invokeCmd('localize_remote_images', {
    noteId,
    urls,
    referer: referer ?? null,
  });
}

export function getSyncStatus(): Promise<SyncStatus> {
  return invokeCmd('get_sync_status');
}

export function checkRemoteVault(
  serverUrl: string,
): Promise<{ initialized: boolean; keyVersion: number | null }> {
  return invokeCmd('check_remote_vault', { serverUrl });
}

export function setupCloudVault(
  serverUrl: string,
  setupToken: string,
  masterPassword: string,
): Promise<VaultSetupResult> {
  return invokeCmd('setup_cloud_vault', {
    serverUrl,
    setupToken,
    masterPassword,
  });
}

export function loginCloudVault(
  serverUrl: string,
  masterPassword: string,
  deviceName?: string,
): Promise<SyncStatus> {
  return invokeCmd('login_cloud_vault', {
    serverUrl,
    masterPassword,
    deviceName: deviceName ?? null,
  });
}

export function unlockLocalVault(masterPassword: string): Promise<SyncStatus> {
  return invokeCmd('unlock_local_vault', { masterPassword });
}

export function lockVault(): Promise<SyncStatus> {
  return invokeCmd('lock_vault');
}

export function disconnectCloudSync(): Promise<SyncStatus> {
  return invokeCmd('disconnect_cloud_sync');
}

export function setAutoSync(enabled: boolean): Promise<SyncStatus> {
  return invokeCmd('set_auto_sync', { enabled });
}

export function setRememberUnlock(enabled: boolean): Promise<SyncStatus> {
  return invokeCmd('set_remember_unlock', { enabled });
}

export function syncNow(): Promise<SyncRunSummary> {
  return invokeCmd('sync_now');
}

export function downloadNoteAttachments(noteId: string): Promise<number> {
  return invokeCmd('download_note_attachments', { noteId });
}

export function getGoogleOAuthConfig(): Promise<GoogleOAuthConfigStatus> {
  return invokeCmd('get_google_oauth_config');
}

export function reauthorizeGoogleDrive(): Promise<void> {
  return invokeCmd('reauthorize_google_drive');
}

export function googleOAuthConnect(
  customClientId?: string,
  customClientSecret?: string,
): Promise<GoogleOAuthConnectResult> {
  return invokeCmd('google_oauth_connect', {
    customClientId: customClientId ?? null,
    customClientSecret: customClientSecret ?? null,
  });
}

export function setupGoogleDriveVault(
  masterPassword: string,
): Promise<VaultSetupResult> {
  return invokeCmd('setup_google_drive_vault', { masterPassword });
}

export function loginGoogleDriveVault(
  masterPassword: string,
): Promise<SyncStatus> {
  return invokeCmd('login_google_drive_vault', { masterPassword });
}

export function getAppPreferences(): Promise<AppPreferences> {
  return invokeCmd('get_app_preferences');
}

export function updateAppPreferences(
  input: UpdateAppPreferencesInput,
): Promise<AppPreferences> {
  return invokeCmd('update_app_preferences', { input });
}

export function setAppLockPasscode(
  currentPasscode: string | null,
  newPasscode: string,
): Promise<AppPreferences> {
  return invokeCmd('set_app_lock_passcode', {
    currentPasscode,
    newPasscode,
  });
}

export function clearAppLockPasscode(
  currentPasscode: string,
): Promise<AppPreferences> {
  return invokeCmd('clear_app_lock_passcode', { currentPasscode });
}

export function verifyAppLockPasscode(passcode: string): Promise<boolean> {
  return invokeCmd('verify_app_lock_passcode', { passcode });
}

export function importUpnxBackup(filePath: string): Promise<UpnxImportReport> {
  return invokeCmd('import_upnx_backup', { filePath });
}

export function importEnexFile(
  filePath: string,
  defaultNotebookId: string | null,
  useFilenameAsNotebook: boolean,
): Promise<EnexImportReport> {
  return invokeCmd('import_enex_file', {
    filePath,
    defaultNotebookId,
    useFilenameAsNotebook,
  });
}

export function detectUpnoteBackups(): Promise<DetectedUpnoteBackup[]> {
  return invokeCmd('detect_upnote_backups');
}

export function readImportTextFile(filePath: string): Promise<string> {
  return invokeCmd('read_import_text_file', { filePath });
}

export function importPdfNote(filePath: string, input: CreateNoteInput): Promise<Note> {
  return invokeCmd('import_pdf_note', { filePath, input });
}

export function getPdfOcr(attachmentId: string, page: number): Promise<Note | null> {
  return invokeCmd('get_pdf_ocr', { attachmentId, page });
}

export function googleOcrPdfPage(attachmentId: string, page: number, jpeg: Uint8Array): Promise<{
  note: Note;
  warning: string | null;
}> {
  return invokeCmd('google_ocr_pdf_page', jpeg, {
    headers: { 'x-pdf-attachment': attachmentId, 'x-pdf-page': String(page) },
  });
}

export function readPdfAttachment(id: string): Promise<ArrayBuffer> {
  return invokeCmd('read_pdf_attachment', { id });
}

export function readImportPdfBytes(filePath: string): Promise<ArrayBuffer> {
  return invokeCmd('read_import_pdf_bytes', { filePath });
}

export function checkForUpdate(): Promise<UpdateCheckResult> {
  return invokeCmd('check_for_update');
}

export function installAvailableUpdate(): Promise<void> {
  return invokeCmd('install_available_update');
}

export function openExternalUrl(url: string): Promise<void> {
  return invokeCmd('open_external_url', { url });
}
