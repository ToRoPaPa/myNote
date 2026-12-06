<script setup lang="ts">
import { onBeforeUnmount, ref, watch } from 'vue';
import { EditorContent, Extension, VueNodeViewRenderer, useEditor } from '@tiptap/vue-3';
import type { Node as PMNode } from '@tiptap/pm/model';
import { NodeSelection, Plugin, PluginKey } from '@tiptap/pm/state';
import { Decoration, DecorationSet } from '@tiptap/pm/view';
import StarterKit from '@tiptap/starter-kit';
import Placeholder from '@tiptap/extension-placeholder';
import Link from '@tiptap/extension-link';
import Underline from '@tiptap/extension-underline';
import Highlight from '@tiptap/extension-highlight';
import TextStyle from '@tiptap/extension-text-style';
import Color from '@tiptap/extension-color';
import TaskList from '@tiptap/extension-task-list';
import TaskItem from '@tiptap/extension-task-item';
import Table from '@tiptap/extension-table';
import TableRow from '@tiptap/extension-table-row';
import TableHeader from '@tiptap/extension-table-header';
import TableCell from '@tiptap/extension-table-cell';
import Image from '@tiptap/extension-image';
import CodeBlockLowlight from '@tiptap/extension-code-block-lowlight';
import { common, createLowlight } from 'lowlight';
import {
  Bold,
  CheckSquare,
  Code,
  FileCode2,
  Heading1,
  Heading2,
  Heading3,
  Highlighter,
  ImagePlus,
  Italic,
  Link2,
  List,
  ListOrdered,
  Minus,
  Quote,
  Redo2,
  Strikethrough,
  Table as TableIcon,
  Underline as UnderlineIcon,
  Undo2,
} from 'lucide-vue-next';
import {
  cleanPastedHtml,
  extractInlineMediaHashes,
  extractMediaSha256,
  isPlainTerminalHtml,
  looksLikeMarkdown,
  markdownToHtml,
  normalizeMediaUrlsForStorage,
  resolveMediaUrlsForWebview,
  sanitizeHtml,
  toWebviewMediaUrl,
} from '@/utils/content';
import { pastedFiles } from '@/utils/clipboard';
import { findTextMatches, type TextMatchRange } from '@/utils/editorTools';
import NoteImageView from './NoteImageView.vue';

interface SearchPluginState {
  query: string;
  caseSensitive: boolean;
  activeIndex: number;
  matches: TextMatchRange[];
  decorations: DecorationSet;
}

const searchPluginKey = new PluginKey<SearchPluginState>('mynoteSearchHighlight');

function computeProseMirrorMatches(
  doc: PMNode,
  query: string,
  caseSensitive: boolean,
): TextMatchRange[] {
  if (!query) return [];
  const matches: TextMatchRange[] = [];

  doc.descendants((node, pos) => {
    if (!node.isTextblock) return true;

    let runText = '';
    let posMap: number[] = [];

    const flushRun = () => {
      if (!runText) return;
      const found = findTextMatches(runText, query, caseSensitive);
      for (const m of found) {
        matches.push({
          from: posMap[m.from],
          to: posMap[m.to - 1] + 1,
        });
      }
      runText = '';
      posMap = [];
    };

    node.forEach((child, offset) => {
      if (child.isText && child.text) {
        const startPos = pos + 1 + offset;
        for (let i = 0; i < child.text.length; i += 1) {
          posMap.push(startPos + i);
        }
        runText += child.text;
      } else {
        flushRun();
      }
    });
    flushRun();

    return false;
  });

  return matches;
}

function buildSearchState(
  doc: PMNode,
  query: string,
  caseSensitive: boolean,
  requestedIndex: number,
): SearchPluginState {
  const matches = computeProseMirrorMatches(doc, query, caseSensitive);
  const activeIndex =
    matches.length > 0
      ? ((requestedIndex % matches.length) + matches.length) % matches.length
      : 0;

  if (matches.length === 0) {
    return {
      query,
      caseSensitive,
      activeIndex,
      matches,
      decorations: DecorationSet.empty,
    };
  }

  const decorations = matches.map((m, idx) =>
    Decoration.inline(m.from, m.to, {
      class:
        idx === activeIndex
          ? 'mynote-find-match mynote-find-match-active'
          : 'mynote-find-match',
    }),
  );

  return {
    query,
    caseSensitive,
    activeIndex,
    matches,
    decorations: DecorationSet.create(doc, decorations),
  };
}

const SearchHighlightExtension = Extension.create({
  name: 'searchHighlight',
  addProseMirrorPlugins() {
    return [
      new Plugin<SearchPluginState>({
        key: searchPluginKey,
        state: {
          init: (_, state) => buildSearchState(state.doc, '', false, 0),
          apply: (tr, prev) => {
            const meta = tr.getMeta(searchPluginKey) as
              | Partial<Pick<SearchPluginState, 'query' | 'caseSensitive' | 'activeIndex'>>
              | undefined;
            if (!meta && !tr.docChanged) {
              return prev;
            }
            const nextQuery = meta?.query ?? prev.query;
            const nextCase = meta?.caseSensitive ?? prev.caseSensitive;
            const nextIndex = meta?.activeIndex ?? prev.activeIndex;
            if (!nextQuery) {
              return prev.query === '' && !meta
                ? prev
                : buildSearchState(tr.doc, '', nextCase, 0);
            }
            return buildSearchState(tr.doc, nextQuery, nextCase, nextIndex);
          },
        },
        props: {
          decorations(state) {
            return searchPluginKey.getState(state)?.decorations ?? DecorationSet.empty;
          },
        },
      }),
    ];
  },
});

const props = defineProps<{
  modelValue: string;
  noteKey: string;
  editable?: boolean;
}>();

const emit = defineEmits<{
  'update:modelValue': [value: string];
  markdownPasted: [];
  requestLink: [currentHref: string];
  requestAttachment: [];
  attachFiles: [files: File[] | Promise<File[]>];
  previewImage: [src: string, alt: string];
  imageRemoved: [sha256: string, immediate: boolean];
  searchStats: [total: number, activeIndex: number];
}>();

const scrollContainerEl = ref<HTMLDivElement | null>(null);
let lastInlineHashes = extractInlineMediaHashes(props.modelValue);

function prepareHtmlForEditor(html: string): string {
  return resolveMediaUrlsForWebview(sanitizeHtml(html));
}

interface NoteImageOptions {
  inline: boolean;
  allowBase64: boolean;
  HTMLAttributes: Record<string, unknown>;
  onPreview?: (src: string, alt: string) => void;
  onDelete?: (src: string) => void;
}

const NoteImage = Image.extend<NoteImageOptions>({
  addOptions() {
    return {
      ...this.parent?.(),
      inline: false,
      allowBase64: false,
      HTMLAttributes: {},
      onPreview: undefined,
      onDelete: undefined,
    };
  },
  addNodeView() {
    return VueNodeViewRenderer(NoteImageView);
  },
});

const lowlight = createLowlight(common);

const editor = useEditor({
  content: prepareHtmlForEditor(props.modelValue),
  editable: props.editable ?? true,
  extensions: [
    StarterKit.configure({
      codeBlock: false,
    }),
    CodeBlockLowlight.configure({
      lowlight,
    }),
    Placeholder.configure({
      placeholder: '開始書寫筆記，支援 Markdown 快捷語法，或直接貼上 Markdown／圖片…',
    }),
    Underline,
    TextStyle,
    Color,
    Highlight.configure({ multicolor: true }),
    Link.configure({
      openOnClick: false,
      HTMLAttributes: {
        rel: 'noopener noreferrer nofollow',
        target: '_blank',
      },
    }),
    TaskList,
    TaskItem.configure({
      nested: true,
    }),
    Table.configure({
      resizable: true,
    }),
    TableRow,
    TableHeader,
    TableCell,
    NoteImage.configure({
      onPreview: (src, alt) => emit('previewImage', src, alt),
      onDelete: (src) => {
        const hash = extractMediaSha256(src);
        if (hash) {
          lastInlineHashes.delete(hash);
          emit('imageRemoved', hash, true);
        }
      },
    }),
    SearchHighlightExtension,
  ],
  editorProps: {
    handleDOMEvents: {
      paste: (_view, event) => {
        if (props.editable === false) return false;
        const files = pastedFiles(event.clipboardData);
        if (!files) return false;
        event.preventDefault();
        emit('attachFiles', files);
        return true;
      },
    },
    transformPastedHTML: (html) => cleanPastedHtml(html),
    handlePaste: (_view, event) => {
      if (props.editable === false) return false;
      const clipboard = event.clipboardData;
      if (!clipboard) return false;

      const plain = clipboard.getData('text/plain');
      const html = clipboard.getData('text/html');
      const hasRichHtml = Boolean(html) && !isPlainTerminalHtml(html);
      const hasAnsiOrSyntaxColors =
        Boolean(html) && /\bcolor\s*:/i.test(cleanPastedHtml(html));

      if (
        plain &&
        !hasRichHtml &&
        !hasAnsiOrSyntaxColors &&
        looksLikeMarkdown(plain)
      ) {
        const converted = prepareHtmlForEditor(markdownToHtml(plain));
        if (converted) {
          event.preventDefault();
          editor.value?.chain().focus().insertContent(converted).run();
          emit('markdownPasted');
          return true;
        }
      }
      return false;
    },
    handleDrop: (_view, event) => {
      if (props.editable === false) return false;
      const files = Array.from(event.dataTransfer?.files ?? []);
      if (files.length > 0) {
        event.preventDefault();
        emit('attachFiles', files);
        return true;
      }
      return false;
    },
  },
  onUpdate: ({ editor: ed }) => {
    const normalized = normalizeMediaUrlsForStorage(ed.getHTML());
    const nextHashes = extractInlineMediaHashes(normalized);
    for (const hash of lastInlineHashes) {
      if (!nextHashes.has(hash)) {
        emit('imageRemoved', hash, false);
      }
    }
    lastInlineHashes = nextHashes;
    emit('update:modelValue', normalized);
    const st = searchPluginKey.getState(ed.state);
    if (st && st.query) {
      emit('searchStats', st.matches.length, st.activeIndex);
    }
  },
});

watch(
  () => props.noteKey,
  () => {
    lastInlineHashes = extractInlineMediaHashes(props.modelValue);
    if (!editor.value) return;
    const clean = prepareHtmlForEditor(props.modelValue);
    if (editor.value.getHTML() !== clean) {
      editor.value.commands.setContent(clean, false);
    }
  },
);

watch(
  () => props.modelValue,
  (val) => {
    if (!editor.value || editor.value.isFocused) return;
    lastInlineHashes = extractInlineMediaHashes(val);
    const clean = prepareHtmlForEditor(val);
    if (editor.value.getHTML() !== clean) {
      editor.value.commands.setContent(clean, false);
    }
  },
);

watch(
  () => props.editable,
  (editable) => {
    editor.value?.setEditable(editable ?? true);
  },
);

onBeforeUnmount(() => {
  editor.value?.destroy();
});

function setLink(href: string) {
  if (!editor.value) return;
  if (!href.trim()) {
    editor.value.chain().focus().extendMarkRange('link').unsetLink().run();
    return;
  }
  editor.value
    .chain()
    .focus()
    .extendMarkRange('link')
    .setLink({ href: href.trim() })
    .run();
}

function handleLinkClick() {
  if (!editor.value) return;
  const previous = (editor.value.getAttributes('link').href as string | undefined) ?? '';
  emit('requestLink', previous);
}

function insertImage(url: string, alt = '') {
  if (!editor.value) return;
  const ed = editor.value;
  const resolved = toWebviewMediaUrl(url);
  const content = [
    { type: 'image', attrs: { src: resolved, alt } },
    { type: 'paragraph' },
  ];

  ed.commands.focus();
  const { selection } = ed.state;
  if (selection instanceof NodeSelection) {
    ed.commands.setTextSelection(selection.to);
  } else if (selection.$from.parent.type.name === 'codeBlock') {
    const afterPos = selection.$from.after();
    ed.chain().insertContentAt(afterPos, content).focus(afterPos + 2).run();
    return;
  }

  const ok = ed.chain().focus().insertContent(content).run();
  if (!ok) {
    const endPos = ed.state.doc.content.size;
    ed.chain().insertContentAt(endPos, content).focus().run();
  }
}

function scrollActiveMatchIntoView() {
  requestAnimationFrame(() => {
    const activeEl = scrollContainerEl.value?.querySelector('.mynote-find-match-active');
    if (activeEl instanceof HTMLElement) {
      activeEl.scrollIntoView({ block: 'center', behavior: 'smooth' });
    }
  });
}

function getSearchResult(): { total: number; activeIndex: number } {
  if (!editor.value) return { total: 0, activeIndex: 0 };
  const st = searchPluginKey.getState(editor.value.state);
  return {
    total: st?.matches.length ?? 0,
    activeIndex: st?.activeIndex ?? 0,
  };
}

function setSearch(
  query: string,
  caseSensitive: boolean,
  activeIndex = 0,
): { total: number; activeIndex: number } {
  if (!editor.value) return { total: 0, activeIndex: 0 };
  const { view } = editor.value;
  view.dispatch(
    view.state.tr.setMeta(searchPluginKey, {
      query,
      caseSensitive,
      activeIndex,
    }),
  );
  const res = getSearchResult();
  if (res.total > 0) {
    scrollActiveMatchIntoView();
  }
  return res;
}

function stepSearch(delta: 1 | -1): { total: number; activeIndex: number } {
  if (!editor.value) return { total: 0, activeIndex: 0 };
  const st = searchPluginKey.getState(editor.value.state);
  if (!st || st.matches.length === 0) {
    return { total: 0, activeIndex: 0 };
  }
  const nextIndex = st.activeIndex + delta;
  const { view } = editor.value;
  view.dispatch(
    view.state.tr.setMeta(searchPluginKey, {
      activeIndex: nextIndex,
    }),
  );
  const res = getSearchResult();
  scrollActiveMatchIntoView();
  return res;
}

function replaceCurrent(
  replacement: string,
): { total: number; activeIndex: number; replaced: number } {
  if (!editor.value || props.editable === false) {
    return { ...getSearchResult(), replaced: 0 };
  }
  const { view } = editor.value;
  const st = searchPluginKey.getState(view.state);
  if (!st || st.matches.length === 0) {
    return { total: 0, activeIndex: 0, replaced: 0 };
  }
  const current = st.matches[st.activeIndex];
  if (!current) {
    return { ...getSearchResult(), replaced: 0 };
  }
  view.dispatch(view.state.tr.insertText(replacement, current.from, current.to));
  const res = getSearchResult();
  if (res.total > 0) {
    scrollActiveMatchIntoView();
  }
  return { ...res, replaced: 1 };
}

function replaceAll(
  replacement: string,
): { total: number; activeIndex: number; replaced: number } {
  if (!editor.value || props.editable === false) {
    return { ...getSearchResult(), replaced: 0 };
  }
  const { view } = editor.value;
  const st = searchPluginKey.getState(view.state);
  if (!st || st.matches.length === 0) {
    return { total: 0, activeIndex: 0, replaced: 0 };
  }
  const count = st.matches.length;
  const tr = view.state.tr;
  for (let i = st.matches.length - 1; i >= 0; i -= 1) {
    const m = st.matches[i];
    tr.insertText(replacement, m.from, m.to);
  }
  view.dispatch(tr);
  return { ...getSearchResult(), replaced: count };
}

function scrollToHeading(domIndex: number) {
  const headings = scrollContainerEl.value?.querySelectorAll(
    '.ProseMirror h1, .ProseMirror h2, .ProseMirror h3',
  );
  const target = headings?.[domIndex];
  if (target instanceof HTMLElement) {
    target.scrollIntoView({ behavior: 'smooth', block: 'start' });
  }
}

function btnClass(active: boolean) {
  return active
    ? 'bg-[var(--accent-soft)] text-[var(--accent)]'
    : 'text-[var(--ink-secondary)] hover:bg-[var(--surface-hover)] hover:text-[var(--ink-primary)]';
}

defineExpose({
  setLink,
  insertImage,
  setSearch,
  stepSearch,
  replaceCurrent,
  replaceAll,
  scrollToHeading,
});
</script>

<template>
  <div class="flex-1 min-h-0 flex flex-col">
    <!-- Formatting Toolbar -->
    <div
      v-if="editor && editable !== false"
      class="border-b border-[var(--border-subtle)]/70 bg-[var(--surface-editor)]"
    >
      <div class="px-8 py-1.5 flex flex-wrap items-center gap-0.5">
      <button
        type="button"
        class="rounded-lg p-1.5 transition"
        :class="btnClass(editor.isActive('heading', { level: 1 }))"
        title="標題 1"
        @click="editor.chain().focus().toggleHeading({ level: 1 }).run()"
      >
        <Heading1 class="h-4 w-4" />
      </button>
      <button
        type="button"
        class="rounded-lg p-1.5 transition"
        :class="btnClass(editor.isActive('heading', { level: 2 }))"
        title="標題 2"
        @click="editor.chain().focus().toggleHeading({ level: 2 }).run()"
      >
        <Heading2 class="h-4 w-4" />
      </button>
      <button
        type="button"
        class="rounded-lg p-1.5 transition"
        :class="btnClass(editor.isActive('heading', { level: 3 }))"
        title="標題 3"
        @click="editor.chain().focus().toggleHeading({ level: 3 }).run()"
      >
        <Heading3 class="h-4 w-4" />
      </button>

      <div class="mx-1 h-4 w-px bg-[var(--border-subtle)]" />

      <button
        type="button"
        class="rounded-lg p-1.5 transition"
        :class="btnClass(editor.isActive('bold'))"
        title="粗體 (Ctrl+B)"
        @click="editor.chain().focus().toggleBold().run()"
      >
        <Bold class="h-4 w-4" />
      </button>
      <button
        type="button"
        class="rounded-lg p-1.5 transition"
        :class="btnClass(editor.isActive('italic'))"
        title="斜體 (Ctrl+I)"
        @click="editor.chain().focus().toggleItalic().run()"
      >
        <Italic class="h-4 w-4" />
      </button>
      <button
        type="button"
        class="rounded-lg p-1.5 transition"
        :class="btnClass(editor.isActive('underline'))"
        title="底線 (Ctrl+U)"
        @click="editor.chain().focus().toggleUnderline().run()"
      >
        <UnderlineIcon class="h-4 w-4" />
      </button>
      <button
        type="button"
        class="rounded-lg p-1.5 transition"
        :class="btnClass(editor.isActive('strike'))"
        title="刪除線"
        @click="editor.chain().focus().toggleStrike().run()"
      >
        <Strikethrough class="h-4 w-4" />
      </button>
      <button
        type="button"
        class="rounded-lg p-1.5 transition"
        :class="btnClass(editor.isActive('highlight'))"
        title="螢光標記"
        @click="editor.chain().focus().toggleHighlight().run()"
      >
        <Highlighter class="h-4 w-4" />
      </button>

      <div class="mx-1 h-4 w-px bg-[var(--border-subtle)]" />

      <button
        type="button"
        class="rounded-lg p-1.5 transition"
        :class="btnClass(editor.isActive('bulletList'))"
        title="項目清單"
        @click="editor.chain().focus().toggleBulletList().run()"
      >
        <List class="h-4 w-4" />
      </button>
      <button
        type="button"
        class="rounded-lg p-1.5 transition"
        :class="btnClass(editor.isActive('orderedList'))"
        title="編號清單"
        @click="editor.chain().focus().toggleOrderedList().run()"
      >
        <ListOrdered class="h-4 w-4" />
      </button>
      <button
        type="button"
        class="rounded-lg p-1.5 transition"
        :class="btnClass(editor.isActive('taskList'))"
        title="待辦清單"
        @click="editor.chain().focus().toggleTaskList().run()"
      >
        <CheckSquare class="h-4 w-4" />
      </button>

      <div class="mx-1 h-4 w-px bg-[var(--border-subtle)]" />

      <button
        type="button"
        class="rounded-lg p-1.5 transition"
        :class="btnClass(editor.isActive('blockquote'))"
        title="引用區塊"
        @click="editor.chain().focus().toggleBlockquote().run()"
      >
        <Quote class="h-4 w-4" />
      </button>
      <button
        type="button"
        class="rounded-lg p-1.5 transition"
        :class="btnClass(editor.isActive('code'))"
        title="行內程式碼"
        @click="editor.chain().focus().toggleCode().run()"
      >
        <Code class="h-4 w-4" />
      </button>
      <button
        type="button"
        class="rounded-lg p-1.5 transition"
        :class="btnClass(editor.isActive('codeBlock'))"
        title="程式碼區塊"
        @click="editor.chain().focus().toggleCodeBlock().run()"
      >
        <FileCode2 class="h-4 w-4" />
      </button>
      <button
        type="button"
        class="rounded-lg p-1.5 transition"
        :class="btnClass(editor.isActive('link'))"
        title="插入／編輯連結"
        @click="handleLinkClick"
      >
        <Link2 class="h-4 w-4" />
      </button>
      <button
        type="button"
        class="rounded-lg p-1.5 transition text-[var(--ink-secondary)] hover:bg-[var(--surface-hover)] hover:text-[var(--ink-primary)] cursor-pointer"
        title="插入圖片或附件"
        @click="emit('requestAttachment')"
      >
        <ImagePlus class="h-4 w-4" />
      </button>
      <button
        type="button"
        class="rounded-lg p-1.5 transition"
        :class="btnClass(editor.isActive('table'))"
        title="插入表格 (3×3)"
        @click="
          editor
            .chain()
            .focus()
            .insertTable({ rows: 3, cols: 3, withHeaderRow: true })
            .run()
        "
      >
        <TableIcon class="h-4 w-4" />
      </button>
      <button
        type="button"
        class="rounded-lg p-1.5 transition text-[var(--ink-secondary)] hover:bg-[var(--surface-hover)] hover:text-[var(--ink-primary)] cursor-pointer"
        title="分隔線"
        @click="editor.chain().focus().setHorizontalRule().run()"
      >
        <Minus class="h-4 w-4" />
      </button>

      <div class="mx-1 h-4 w-px bg-[var(--border-subtle)]" />

      <button
        type="button"
        class="rounded-lg p-1.5 transition text-[var(--ink-secondary)] hover:bg-[var(--surface-hover)] hover:text-[var(--ink-primary)] disabled:opacity-35 cursor-pointer"
        title="復原"
        :disabled="!editor.can().undo()"
        @click="editor.chain().focus().undo().run()"
      >
        <Undo2 class="h-4 w-4" />
      </button>
      <button
        type="button"
        class="rounded-lg p-1.5 transition text-[var(--ink-secondary)] hover:bg-[var(--surface-hover)] hover:text-[var(--ink-primary)] disabled:opacity-35 cursor-pointer"
        title="重做"
        :disabled="!editor.can().redo()"
        @click="editor.chain().focus().redo().run()"
      >
        <Redo2 class="h-4 w-4" />
      </button>
      </div>
    </div>

    <!-- Scrollable Writing Area -->
    <div ref="scrollContainerEl" class="flex-1 min-h-0 overflow-y-auto tiptap-editor">
      <div class="max-w-4xl px-8 py-5">
        <EditorContent :editor="editor" />
      </div>
    </div>
  </div>
</template>
