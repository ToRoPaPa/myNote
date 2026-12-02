<script setup lang="ts">
import { onBeforeUnmount, watch } from 'vue';
import { EditorContent, useEditor } from '@tiptap/vue-3';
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
  isPlainTerminalHtml,
  looksLikeMarkdown,
  markdownToHtml,
  normalizeMediaUrlsForStorage,
  resolveMediaUrlsForWebview,
  sanitizeHtml,
  toWebviewMediaUrl,
} from '@/utils/content';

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
  attachFiles: [files: File[]];
  previewImage: [src: string, alt: string];
}>();

function prepareHtmlForEditor(html: string): string {
  return resolveMediaUrlsForWebview(sanitizeHtml(html));
}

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
    Image,
  ],
  editorProps: {
    transformPastedHTML: (html) => cleanPastedHtml(html),
    handlePaste: (_view, event) => {
      if (props.editable === false) return false;
      const clipboard = event.clipboardData;
      if (!clipboard) return false;

      const files = Array.from(clipboard.files ?? []);
      if (files.length > 0) {
        event.preventDefault();
        emit('attachFiles', files);
        return true;
      }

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
    handleClick: (_view, _pos, event) => {
      const target = event.target as HTMLElement | null;
      if (target && target.tagName === 'IMG') {
        const src = (target as HTMLImageElement).src;
        const alt = (target as HTMLImageElement).alt || '';
        if (src) {
          emit('previewImage', src, alt);
          return true;
        }
      }
      return false;
    },
  },
  onUpdate: ({ editor: ed }) => {
    emit('update:modelValue', normalizeMediaUrlsForStorage(ed.getHTML()));
  },
});

watch(
  () => props.noteKey,
  () => {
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
  editor.value
    .chain()
    .focus()
    .setImage({ src: toWebviewMediaUrl(url), alt })
    .run();
}

function btnClass(active: boolean) {
  return active
    ? 'bg-indigo-100 dark:bg-indigo-900/60 text-indigo-700 dark:text-indigo-300'
    : 'text-neutral-600 dark:text-neutral-300 hover:bg-neutral-100 dark:hover:bg-neutral-800';
}

defineExpose({ setLink, insertImage });
</script>

<template>
  <div class="flex-1 min-h-0 flex flex-col">
    <!-- Formatting Toolbar -->
    <div
      v-if="editor && editable !== false"
      class="flex flex-wrap items-center gap-0.5 border-b border-neutral-200/80 dark:border-neutral-800 px-4 py-1.5 bg-neutral-50/70 dark:bg-neutral-900/40"
    >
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

      <div class="mx-1 h-4 w-px bg-neutral-200 dark:bg-neutral-700" />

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

      <div class="mx-1 h-4 w-px bg-neutral-200 dark:bg-neutral-700" />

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

      <div class="mx-1 h-4 w-px bg-neutral-200 dark:bg-neutral-700" />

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
        class="rounded-lg p-1.5 transition text-neutral-600 dark:text-neutral-300 hover:bg-neutral-100 dark:hover:bg-neutral-800"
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
        class="rounded-lg p-1.5 transition text-neutral-600 dark:text-neutral-300 hover:bg-neutral-100 dark:hover:bg-neutral-800"
        title="分隔線"
        @click="editor.chain().focus().setHorizontalRule().run()"
      >
        <Minus class="h-4 w-4" />
      </button>

      <div class="mx-1 h-4 w-px bg-neutral-200 dark:bg-neutral-700" />

      <button
        type="button"
        class="rounded-lg p-1.5 transition text-neutral-600 dark:text-neutral-300 hover:bg-neutral-100 dark:hover:bg-neutral-800 disabled:opacity-35"
        title="復原"
        :disabled="!editor.can().undo()"
        @click="editor.chain().focus().undo().run()"
      >
        <Undo2 class="h-4 w-4" />
      </button>
      <button
        type="button"
        class="rounded-lg p-1.5 transition text-neutral-600 dark:text-neutral-300 hover:bg-neutral-100 dark:hover:bg-neutral-800 disabled:opacity-35"
        title="重做"
        :disabled="!editor.can().redo()"
        @click="editor.chain().focus().redo().run()"
      >
        <Redo2 class="h-4 w-4" />
      </button>
    </div>

    <!-- Scrollable Writing Area -->
    <div class="flex-1 min-h-0 overflow-y-auto px-10 py-5 tiptap-editor">
      <div class="max-w-4xl">
        <EditorContent :editor="editor" />
      </div>
    </div>
  </div>
</template>
