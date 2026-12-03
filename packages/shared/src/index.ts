export type EditorMode = 'wysiwyg' | 'markdown' | 'html';

export type SyncItemType = 'note' | 'notebook' | 'tag' | 'attachment_meta';

export type AttachmentSyncStatus = 'pending' | 'uploaded' | 'remote' | 'downloaded' | 'error';

export interface Notebook {
  id: string;
  parentId: string | null;
  name: string;
  icon: string | null;
  color: string | null;
  sortOrder: number;
  createdAt: string;
  updatedAt: string;
  deletedAt: string | null;
  version: number;
  dirty: boolean;
  noteCount?: number;
}

export interface CreateNotebookInput {
  parentId?: string | null;
  name: string;
  icon?: string | null;
  color?: string | null;
  sortOrder?: number;
  createdAt?: string;
  updatedAt?: string;
}

export interface UpdateNotebookInput {
  id: string;
  parentId?: string | null;
  name?: string;
  icon?: string | null;
  color?: string | null;
  sortOrder?: number;
}

export interface Tag {
  id: string;
  name: string;
  color: string | null;
  createdAt: string;
  updatedAt: string;
  deletedAt: string | null;
  version: number;
  dirty: boolean;
  noteCount?: number;
}

export interface CreateTagInput {
  name: string;
  color?: string | null;
}

export interface UpdateTagInput {
  id: string;
  name: string;
  color?: string | null;
}

export interface Note {
  id: string;
  notebookId: string | null;
  title: string;
  contentHtml: string;
  contentPlain: string;
  excerpt: string;
  editorMode: EditorMode;
  sourceUrl: string | null;
  isPinned: boolean;
  isTrashed: boolean;
  trashedAt: string | null;
  createdAt: string;
  updatedAt: string;
  deletedAt: string | null;
  version: number;
  dirty: boolean;
  tags: Tag[];
}

export interface NoteListItem {
  id: string;
  notebookId: string | null;
  title: string;
  excerpt: string;
  editorMode: EditorMode;
  sourceUrl: string | null;
  isPinned: boolean;
  isTrashed: boolean;
  trashedAt: string | null;
  createdAt: string;
  updatedAt: string;
  version: number;
  dirty: boolean;
}

export interface CreateNoteInput {
  notebookId?: string | null;
  title?: string;
  contentHtml?: string;
  contentPlain?: string;
  editorMode?: EditorMode;
  sourceUrl?: string | null;
  isPinned?: boolean;
  isTrashed?: boolean;
  createdAt?: string;
  updatedAt?: string;
  tagIds?: string[];
}

export interface UpdateNoteInput {
  id: string;
  notebookId?: string | null;
  title?: string;
  contentHtml?: string;
  contentPlain?: string;
  editorMode?: EditorMode;
  sourceUrl?: string | null;
  isPinned?: boolean;
  updatedAt?: string;
}

export interface NoteFilter {
  notebookId?: string | null;
  unassignedOnly?: boolean;
  tagId?: string | null;
  pinnedOnly?: boolean;
  trashedOnly?: boolean;
  limit?: number;
  offset?: number;
}

export interface Attachment {
  id: string;
  noteId: string;
  sha256: string;
  filename: string;
  mimeType: string;
  sizeBytes: number;
  localPath: string | null;
  r2Key: string | null;
  encKeyB64: string | null;
  syncStatus: AttachmentSyncStatus;
  createdAt: string;
  updatedAt: string;
  deletedAt: string | null;
  version: number;
  dirty: boolean;
}

export interface AttachmentWithUrl extends Attachment {
  mediaUrl: string;
}

export interface CleanupReport {
  removedFiles: number;
  freedBytes: number;
}

export interface FetchedWebPage {
  finalUrl: string;
  html: string;
  contentType: string;
}

export interface LocalizedImageResult {
  originalUrl: string;
  attachment: AttachmentWithUrl;
}

export interface NoteRevision {
  id: string;
  noteId: string;
  title: string;
  contentHtml: string;
  createdAt: string;
}

export interface SearchHit {
  noteId: string;
  notebookId: string | null;
  title: string;
  snippet: string;
  updatedAt: string;
  isPinned: boolean;
  isTrashed: boolean;
}

export interface AppStatus {
  dbPath: string;
  noteCount: number;
  notebookCount: number;
  tagCount: number;
  vaultUnlocked: boolean;
}

export interface KdfParams {
  mCostKib: number;
  tCost: number;
  pCost: number;
}

export interface WrappedKey {
  nonceB64: string;
  ciphertextB64: string;
}

export interface SyncEnvelope {
  id: string;
  itemType: SyncItemType;
  version: number;
  serverSeq: number;
  deleted: boolean;
  updatedAt: string;
  nonceB64: string;
  encryptedPayloadB64: string;
  keyVersion: number;
}

export interface SyncPushItem {
  id: string;
  itemType: SyncItemType;
  baseVersion: number;
  deleted: boolean;
  updatedAt: string;
  nonceB64: string;
  encryptedPayloadB64: string;
  keyVersion: number;
}

export interface SyncPushRequest {
  items: SyncPushItem[];
}

export interface SyncPushAccepted {
  id: string;
  version: number;
  serverSeq: number;
}

export interface SyncPushConflict {
  id: string;
  itemType: SyncItemType;
  serverItem: SyncEnvelope;
}

export interface SyncPushResponse {
  accepted: SyncPushAccepted[];
  conflicts: SyncPushConflict[];
  latestServerSeq: number;
}

export interface SyncPullResponse {
  items: SyncEnvelope[];
  latestServerSeq: number;
  hasMore: boolean;
}

export interface VaultSetupRequest {
  setupToken: string;
  saltB64: string;
  kdfParams: KdfParams;
  authKeyB64: string;
  wrappedDek: WrappedKey;
  recoveryWrappedDek?: WrappedKey;
}

export interface VaultLoginRequest {
  authKeyB64: string;
  deviceName?: string;
}

export interface VaultAuthResponse {
  accessToken: string;
  refreshToken: string;
  saltB64: string;
  kdfParams: KdfParams;
  wrappedDek: WrappedKey;
  recoveryWrappedDek?: WrappedKey;
  keyVersion: number;
}

export type VaultParamsResponse =
  | { initialized: false }
  | {
      initialized: true;
      saltB64: string;
      kdfParams: KdfParams;
      keyVersion: number;
    };

export interface VaultRefreshRequest {
  refreshToken: string;
}

export interface VaultRefreshResponse {
  accessToken: string;
  refreshToken: string;
}

export interface VaultRotatePasswordRequest {
  newSaltB64: string;
  newKdfParams: KdfParams;
  newAuthKeyB64: string;
  newWrappedDek: WrappedKey;
  newRecoveryWrappedDek?: WrappedKey;
}

export interface AttachmentUploadResponse {
  id: string;
  r2Key: string;
  sizeBytes: number;
  createdAt: string;
}

export type SyncProvider = 'cloudflare' | 'google_drive';

export interface SyncStatus {
  configured: boolean;
  unlocked: boolean;
  syncing: boolean;
  autoSync: boolean;
  rememberUnlock: boolean;
  provider: SyncProvider | null;
  accountEmail: string | null;
  serverUrl: string | null;
  lastSyncAt: string | null;
  lastError: string | null;
  pendingCount: number;
  keyVersion: number;
}

export interface GoogleOAuthConfigStatus {
  hasBuiltinClient: boolean;
  customClientId: string | null;
  hasCustomClientSecret: boolean;
}

export interface GoogleOAuthConnectResult {
  email: string;
  vaultInitialized: boolean;
  keyVersion: number | null;
}

export interface SyncRunSummary {
  pushed: number;
  pulled: number;
  conflicts: number;
  uploadedAttachments: number;
  downloadedAttachments: number;
  syncedAt: string;
}

export type SyncProgressPhase =
  | 'pulling'
  | 'uploading_attachments'
  | 'pushing_notes'
  | 'downloading_attachments'
  | 'finalizing';

export interface SyncProgressEvent {
  phase: SyncProgressPhase;
  completed: number;
  total: number;
  percent: number;
  detail: string | null;
}

export interface VaultSetupResult {
  recoveryKey: string;
  status: SyncStatus;
}

export interface AppPreferences {
  closeToTray: boolean;
  globalShortcutEnabled: boolean;
  appLockEnabled: boolean;
  appLockIdleMinutes: number;
}

export interface UpdateAppPreferencesInput {
  closeToTray?: boolean;
  globalShortcutEnabled?: boolean;
  appLockIdleMinutes?: number;
}

export interface UpnxImportReport {
  notebooksImported: number;
  tagsImported: number;
  notesImported: number;
  trashedNotesImported: number;
  attachmentsImported: number;
}

export interface EnexImportReport {
  notebooksImported: number;
  tagsImported: number;
  notesImported: number;
  attachmentsImported: number;
  skippedDuplicates: number;
}

export interface ImportProgressEvent {
  filename: string;
  notesImported: number;
  attachmentsImported: number;
  percent: number;
  stage: string;
}

export interface DetectedUpnoteBackup {
  filePath: string;
  filename: string;
  modifiedAt: string;
  sizeBytes: number;
  accountId: string;
}

export type InstallKind = 'appimage' | 'linux_package' | 'windows' | 'macos' | 'other';

export interface UpdateCheckResult {
  available: boolean;
  currentVersion: string;
  latestVersion: string | null;
  notes: string | null;
  downloadUrl: string;
  canSelfUpdate: boolean;
  installKind: InstallKind;
}

export interface UpdateDownloadProgress {
  downloaded: number;
  total: number | null;
}
