import { invoke } from '@tauri-apps/api/core';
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

export function getAppStatus(): Promise<AppStatus> {
  return invoke('get_app_status');
}

export function listNotebooks(): Promise<Notebook[]> {
  return invoke('list_notebooks');
}

export function createNotebook(input: CreateNotebookInput): Promise<Notebook> {
  return invoke('create_notebook', { input });
}

export function updateNotebook(input: UpdateNotebookInput): Promise<Notebook> {
  return invoke('update_notebook', { input });
}

export function deleteNotebook(id: string): Promise<void> {
  return invoke('delete_notebook', { id });
}

export function listNotes(filter: NoteFilter = {}): Promise<NoteListItem[]> {
  return invoke('list_notes', { filter });
}

export function getNote(id: string): Promise<Note> {
  return invoke('get_note', { id });
}

export function createNote(input: CreateNoteInput = {}): Promise<Note> {
  return invoke('create_note', { input });
}

export function updateNote(input: UpdateNoteInput): Promise<Note> {
  return invoke('update_note', { input });
}

export function trashNote(id: string): Promise<void> {
  return invoke('trash_note', { id });
}

export function restoreNote(id: string): Promise<void> {
  return invoke('restore_note', { id });
}

export function deleteNotePermanently(id: string): Promise<void> {
  return invoke('delete_note_permanently', { id });
}

export function listTags(): Promise<Tag[]> {
  return invoke('list_tags');
}

export function createTag(input: CreateTagInput): Promise<Tag> {
  return invoke('create_tag', { input });
}

export function renameTag(input: UpdateTagInput): Promise<Tag> {
  return invoke('rename_tag', { input });
}

export function deleteTag(id: string): Promise<void> {
  return invoke('delete_tag', { id });
}

export function setNoteTags(noteId: string, tagIds: string[]): Promise<Note> {
  return invoke('set_note_tags', { noteId, tagIds });
}

export function listNoteRevisions(noteId: string): Promise<NoteRevision[]> {
  return invoke('list_note_revisions', { noteId });
}

export function createNoteRevision(noteId: string): Promise<NoteRevision> {
  return invoke('create_note_revision', { noteId });
}

export function searchNotes(
  query: string,
  options: { includeTrashed?: boolean; notebookId?: string | null; limit?: number } = {},
): Promise<SearchHit[]> {
  return invoke('search_notes', {
    query,
    includeTrashed: options.includeTrashed ?? false,
    notebookId: options.notebookId ?? null,
    limit: options.limit ?? 50,
  });
}

export function saveAttachmentBytes(
  noteId: string,
  filename: string,
  data: Uint8Array,
  mimeType?: string,
): Promise<AttachmentWithUrl> {
  return invoke('save_attachment_bytes', {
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
  return invoke('save_attachment_from_path', { noteId, filePath });
}

export function listNoteAttachments(noteId: string): Promise<AttachmentWithUrl[]> {
  return invoke('list_note_attachments', { noteId });
}

export function deleteAttachment(id: string): Promise<void> {
  return invoke('delete_attachment', { id });
}

export function exportAttachmentToPath(id: string, targetPath: string): Promise<void> {
  return invoke('export_attachment_to_path', { id, targetPath });
}

export function cleanupOrphanAttachments(): Promise<CleanupReport> {
  return invoke('cleanup_orphan_attachments');
}

export function fetchWebPage(url: string): Promise<FetchedWebPage> {
  return invoke('fetch_web_page', { url });
}

export function localizeRemoteImages(
  noteId: string,
  urls: string[],
  referer?: string,
): Promise<LocalizedImageResult[]> {
  return invoke('localize_remote_images', {
    noteId,
    urls,
    referer: referer ?? null,
  });
}

export function getSyncStatus(): Promise<SyncStatus> {
  return invoke('get_sync_status');
}

export function checkRemoteVault(
  serverUrl: string,
): Promise<{ initialized: boolean; keyVersion: number | null }> {
  return invoke('check_remote_vault', { serverUrl });
}

export function setupCloudVault(
  serverUrl: string,
  setupToken: string,
  masterPassword: string,
): Promise<VaultSetupResult> {
  return invoke('setup_cloud_vault', {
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
  return invoke('login_cloud_vault', {
    serverUrl,
    masterPassword,
    deviceName: deviceName ?? null,
  });
}

export function unlockLocalVault(masterPassword: string): Promise<SyncStatus> {
  return invoke('unlock_local_vault', { masterPassword });
}

export function lockVault(): Promise<SyncStatus> {
  return invoke('lock_vault');
}

export function disconnectCloudSync(): Promise<SyncStatus> {
  return invoke('disconnect_cloud_sync');
}

export function setAutoSync(enabled: boolean): Promise<SyncStatus> {
  return invoke('set_auto_sync', { enabled });
}

export function setRememberUnlock(enabled: boolean): Promise<SyncStatus> {
  return invoke('set_remember_unlock', { enabled });
}

export function syncNow(): Promise<SyncRunSummary> {
  return invoke('sync_now');
}

export function downloadNoteAttachments(noteId: string): Promise<number> {
  return invoke('download_note_attachments', { noteId });
}

export function getGoogleOAuthConfig(): Promise<GoogleOAuthConfigStatus> {
  return invoke('get_google_oauth_config');
}

export function googleOAuthConnect(
  customClientId?: string,
  customClientSecret?: string,
): Promise<GoogleOAuthConnectResult> {
  return invoke('google_oauth_connect', {
    customClientId: customClientId ?? null,
    customClientSecret: customClientSecret ?? null,
  });
}

export function setupGoogleDriveVault(
  masterPassword: string,
): Promise<VaultSetupResult> {
  return invoke('setup_google_drive_vault', { masterPassword });
}

export function loginGoogleDriveVault(
  masterPassword: string,
): Promise<SyncStatus> {
  return invoke('login_google_drive_vault', { masterPassword });
}

export function getAppPreferences(): Promise<AppPreferences> {
  return invoke('get_app_preferences');
}

export function updateAppPreferences(
  input: UpdateAppPreferencesInput,
): Promise<AppPreferences> {
  return invoke('update_app_preferences', { input });
}

export function setAppLockPasscode(
  currentPasscode: string | null,
  newPasscode: string,
): Promise<AppPreferences> {
  return invoke('set_app_lock_passcode', {
    currentPasscode,
    newPasscode,
  });
}

export function clearAppLockPasscode(
  currentPasscode: string,
): Promise<AppPreferences> {
  return invoke('clear_app_lock_passcode', { currentPasscode });
}

export function verifyAppLockPasscode(passcode: string): Promise<boolean> {
  return invoke('verify_app_lock_passcode', { passcode });
}

export function importUpnxBackup(filePath: string): Promise<UpnxImportReport> {
  return invoke('import_upnx_backup', { filePath });
}

export function importEnexFile(
  filePath: string,
  defaultNotebookId: string | null,
  useFilenameAsNotebook: boolean,
): Promise<EnexImportReport> {
  return invoke('import_enex_file', {
    filePath,
    defaultNotebookId,
    useFilenameAsNotebook,
  });
}

export function detectUpnoteBackups(): Promise<DetectedUpnoteBackup[]> {
  return invoke('detect_upnote_backups');
}

export function readImportTextFile(filePath: string): Promise<string> {
  return invoke('read_import_text_file', { filePath });
}

export function checkForUpdate(): Promise<UpdateCheckResult> {
  return invoke('check_for_update');
}

export function installAvailableUpdate(): Promise<void> {
  return invoke('install_available_update');
}

export function openExternalUrl(url: string): Promise<void> {
  return invoke('open_external_url', { url });
}
