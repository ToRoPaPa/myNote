// @vitest-environment jsdom
import { afterEach, describe, expect, it, vi } from 'vitest';
import { readClipboardImage } from '@/api/tauri';
import { pastedFiles } from './clipboard';

vi.mock('@/api/tauri', () => ({ readClipboardImage: vi.fn() }));

function clipboard(overrides: Partial<DataTransfer> = {}): DataTransfer {
  return {
    files: [],
    items: [],
    getData: () => '',
    ...overrides,
  } as unknown as DataTransfer;
}

describe('pasting files from the clipboard', () => {
  afterEach(() => vi.restoreAllMocks());

  it('uses an image file item when the file list is empty', () => {
    const photo = new File(['pixels'], 'photo.png', { type: 'image/png' });
    const items = [{ kind: 'file', getAsFile: () => photo }];
    expect(pastedFiles(clipboard({ items: items as unknown as DataTransferItemList })))
      .toEqual([photo]);
  });

  it('uses the file list once when the same image is also exposed as an item', () => {
    const photo = new File(['pixels'], 'photo.png', { type: 'image/png' });
    const getAsFile = vi.fn(() => photo);
    const items = [{ kind: 'file', getAsFile }];
    expect(pastedFiles(clipboard({
      files: [photo] as unknown as FileList,
      items: items as unknown as DataTransferItemList,
    }))).toEqual([photo]);
    expect(getAsFile).not.toHaveBeenCalled();
  });

  it('converts an embedded clipboard image into a file', () => {
    const result = pastedFiles(clipboard({
      getData: (type) => type === 'text/html' ? '<img src="data:image/jpeg;base64,AQID">' : '',
    }));
    expect(result).toEqual([expect.objectContaining({
      name: '剪貼簿圖片.jpg', size: 3, type: 'image/jpeg',
    })]);
  });

  it('converts embedded SVG and parameterized data-URI clipboard images into files', () => {
    const svgResult = pastedFiles(clipboard({
      getData: (type) => type === 'text/html' ? '<img src="data:image/svg+xml;base64,PHN2Zz48L3N2Zz4=">' : '',
    }));
    expect(svgResult).toEqual([expect.objectContaining({
      name: '剪貼簿圖片.svg', type: 'image/svg+xml',
    })]);

    const paramResult = pastedFiles(clipboard({
      getData: (type) => type === 'text/html' ? '<img src="data:image/png;charset=utf-8;base64,AQID">' : '',
    }));
    expect(paramResult).toEqual([expect.objectContaining({
      name: '剪貼簿圖片.png', size: 3, type: 'image/png',
    })]);
  });

  it('leaves text and rich HTML pastes to the editor', () => {
    expect(pastedFiles(clipboard({ getData: (type) => type === 'text/plain' ? '漢字' : '' })))
      .toBeNull();
    expect(pastedFiles(clipboard({
      getData: (type) => type === 'text/html' ? '<p>說明<img src="data:image/png;base64,AQID"></p>' : '',
    }))).toBeNull();
  });

  it('reads the native clipboard on Linux when the WebView exposes no contents', async () => {
    vi.spyOn(navigator, 'userAgent', 'get').mockReturnValue('X11; Linux x86_64');
    vi.mocked(readClipboardImage).mockResolvedValue(new Uint8Array([1, 2, 3]).buffer);
    expect(await pastedFiles(clipboard())).toEqual([expect.objectContaining({
      name: '剪貼簿圖片.png', size: 3, type: 'image/png',
    })]);
  });
});
