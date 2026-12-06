// @vitest-environment jsdom
import { createApp, h, nextTick } from 'vue';
import { expect, it, vi } from 'vitest';
import MergeNotesModal from './MergeNotesModal.vue';

it.each([true, false])('submits the displayed order with keep originals set to %s', async (keepOriginals) => {
  const onMerge = vi.fn();
  const notes = [
    { id: 'a', title: '甲' },
    { id: 'b', title: '乙' },
    { id: 'c', title: '丙' },
  ];
  const host = document.createElement('div');
  document.body.append(host);
  // jsdom does not provide the native modal dialog API.
  const showModal = vi.fn();
  const dialog = HTMLDialogElement.prototype;
  const original = Object.getOwnPropertyDescriptor(dialog, 'showModal');
  Object.defineProperty(dialog, 'showModal', { configurable: true, value: showModal });
  const app = createApp({
    render: () => h(MergeNotesModal, { notes, busy: false, error: null, onMerge }),
  });

  try {
    app.mount(host);
    host.querySelector<HTMLButtonElement>('button[aria-label="上移「丙」"]')!.click();
    await nextTick();
    host.querySelector<HTMLButtonElement>('button[aria-label="下移「甲」"]')!.click();
    await nextTick();
    expect([...host.querySelectorAll('li [title]:not(button)')].map((node) => node.textContent))
      .toEqual(['丙', '甲', '乙']);
    const checkbox = host.querySelector<HTMLInputElement>('input[type="checkbox"]')!;
    expect(checkbox.checked).toBe(true);
    if (!keepOriginals) {
      checkbox.click();
      await nextTick();
    }
    [...host.querySelectorAll('button')].find((button) => button.textContent?.trim() === '合併為新筆記')!.click();
    expect(onMerge).toHaveBeenCalledWith(['c', 'a', 'b'], keepOriginals);
  } finally {
    app.unmount();
    host.remove();
    if (original) Object.defineProperty(dialog, 'showModal', original);
    else Reflect.deleteProperty(dialog, 'showModal');
  }
});
