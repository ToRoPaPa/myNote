// @vitest-environment jsdom
import { createApp, h, nextTick } from 'vue';
import { createPinia, setActivePinia } from 'pinia';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { AttachmentWithUrl } from '@mynote/shared';

vi.mock('@tauri-apps/plugin-dialog', () => ({
  save: vi.fn().mockResolvedValue(null),
}));

vi.mock('@/api/tauri', () => ({
  exportAttachmentToPath: vi.fn().mockResolvedValue(undefined),
}));

import AttachmentBar from './AttachmentBar.vue';

function makeAttachment(partial: Partial<AttachmentWithUrl> & { id: string }): AttachmentWithUrl {
  return {
    noteId: 'note-1',
    sha256: 'a'.repeat(64),
    filename: 'photo.png',
    mimeType: 'image/png',
    sizeBytes: 1024,
    localPath: null,
    r2Key: null,
    encKeyB64: null,
    syncStatus: 'pending',
    createdAt: '',
    updatedAt: '',
    deletedAt: null,
    version: 1,
    dirty: false,
    mediaUrl: `mynote-media://localhost/${'a'.repeat(64)}`,
    ...partial,
  };
}

describe('AttachmentBar', () => {
  const originalMatchMedia = Object.getOwnPropertyDescriptor(window, 'matchMedia');

  beforeEach(() => {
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
    if (originalMatchMedia) {
      Object.defineProperty(window, 'matchMedia', originalMatchMedia);
    } else {
      Reflect.deleteProperty(window, 'matchMedia');
    }
  });

  it('auto-expands uninserted image attachments with clear insert buttons and keeps non-image attachments collapsed', async () => {
    const pinia = createPinia();
    setActivePinia(pinia);

    const img1 = makeAttachment({ id: 'img-1', filename: 'first.png' });
    const img2 = makeAttachment({ id: 'img-2', filename: 'second.jpg', mimeType: 'image/jpeg' });
    const onInsertImage = vi.fn();
    const onInsertAllImages = vi.fn();

    const hostImages = document.createElement('div');
    document.body.append(hostImages);
    const appImages = createApp({
      render: () =>
        h(AttachmentBar, {
          attachments: [img1, img2],
          editable: true,
          onInsertImage,
          onInsertAllImages,
        }),
    });
    appImages.use(pinia);

    try {
      appImages.mount(hostImages);
      await nextTick();

      expect(hostImages.textContent).toContain('2 張圖片尚未插入內文');
      expect(hostImages.textContent).toContain('first.png');
      expect(hostImages.textContent).toContain('未顯示於內文');

      const insertBtn = [...hostImages.querySelectorAll('button')].find(
        (btn) => btn.textContent?.trim() === '插入到筆記',
      )!;
      insertBtn.click();
      expect(onInsertImage).toHaveBeenCalledWith(img1);

      const insertAllBtn = [...hostImages.querySelectorAll('button')].find(
        (btn) => btn.textContent?.trim() === '全部插入到筆記',
      )!;
      insertAllBtn.click();
      expect(onInsertAllImages).toHaveBeenCalledWith([img1, img2]);
    } finally {
      appImages.unmount();
      hostImages.remove();
    }

    const pdf = makeAttachment({
      id: 'pdf-1',
      filename: 'manual.pdf',
      mimeType: 'application/pdf',
    });
    const hostPdf = document.createElement('div');
    document.body.append(hostPdf);
    const appPdf = createApp({
      render: () => h(AttachmentBar, { attachments: [pdf], editable: true }),
    });
    appPdf.use(pinia);

    try {
      appPdf.mount(hostPdf);
      await nextTick();
      expect(hostPdf.textContent).toContain('本篇附件（1）');
      expect(hostPdf.textContent).not.toContain('manual.pdf');
    } finally {
      appPdf.unmount();
      hostPdf.remove();
    }
  });
});
