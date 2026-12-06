import { readClipboardImage } from '@/api/tauri';

const rasterImage = /^image\/(png|jpeg|jpg|gif|webp|avif|bmp|tiff|x-icon|svg\+xml|heic|heif)$/i;

function embeddedImage(src: string): File | null {
  const match = /^data:(image\/[\w.+-]+)(?:;[^;,]+)*;base64,([\w+/=\s]+)$/i.exec(src);
  if (!match || !rasterImage.test(match[1])) return null;
  try {
    const bytes = Uint8Array.from(atob(match[2]), (char) => char.charCodeAt(0));
    return new File([bytes], clipboardFilename(match[1]), { type: match[1] });
  } catch {
    return null;
  }
}

export function clipboardFilename(mimeType: string): string {
  const subtype = rasterImage.exec(mimeType)?.[1].toLowerCase();
  const ext =
    subtype === 'jpeg' || subtype === 'jpg'
      ? 'jpg'
      : subtype === 'svg+xml'
        ? 'svg'
        : subtype === 'x-icon'
          ? 'ico'
          : subtype ?? 'png';
  return `剪貼簿圖片.${ext}`;
}

async function readImageFallback(): Promise<File[]> {
  if (/Linux/i.test(navigator.userAgent) && !/Android/i.test(navigator.userAgent)) {
    const bytes = await readClipboardImage();
    return bytes.byteLength > 0
      ? [new File([bytes], clipboardFilename('image/png'), { type: 'image/png' })]
      : [];
  }
  const items = await navigator.clipboard?.read?.().catch(() => []);
  const files: File[] = [];
  for (const item of items ?? []) {
    const type = item.types.find((mime) => rasterImage.test(mime));
    if (!type) continue;
    const blob = await item.getType(type);
    files.push(new File([blob], clipboardFilename(type), { type }));
  }
  return files;
}

// Return null to leave normal text and rich HTML pastes to the editor.
export function pastedFiles(clipboard: DataTransfer | null): File[] | Promise<File[]> | null {
  const files = Array.from(clipboard?.files ?? []).filter((file) => file.size > 0);
  if (files.length > 0) return files;

  for (const item of Array.from(clipboard?.items ?? [])) {
    if (item.kind !== 'file') continue;
    const file = item.getAsFile();
    if (file && file.size > 0) files.push(file);
  }
  if (files.length > 0) return files;

  const html = clipboard?.getData('text/html');
  const advertisesImage = clipboard?.types?.some((type) => rasterImage.test(type));
  if (html) {
    const template = document.createElement('template');
    template.innerHTML = html;
    const images = Array.from(template.content.querySelectorAll('img[src]'));
    if (images.length === 0 || template.content.textContent?.trim()) return null;

    for (const image of images) {
      const file = embeddedImage(image.getAttribute('src') ?? '');
      if (file) files.push(file);
    }
    if (files.length > 0) return files;
    if (advertisesImage || images.every((image) => /^(?:blob:|webkit-fake-url:)/i.test(image.getAttribute('src') ?? ''))) {
      return readImageFallback();
    }
    return null;
  }

  if (advertisesImage) return readImageFallback();
  if (clipboard?.getData('text/plain') || clipboard?.getData('text/uri-list')) return null;
  return readImageFallback();
}
