<script setup lang="ts">
import { onBeforeUnmount, onMounted, ref, watch } from 'vue';
import { basicSetup, EditorView } from 'codemirror';
import { Compartment, EditorState } from '@codemirror/state';
import { markdown } from '@codemirror/lang-markdown';
import { html } from '@codemirror/lang-html';
import { oneDark } from '@codemirror/theme-one-dark';

const props = defineProps<{
  modelValue: string;
  language: 'markdown' | 'html';
  dark: boolean;
  readOnly?: boolean;
}>();

const emit = defineEmits<{
  'update:modelValue': [value: string];
}>();

const containerEl = ref<HTMLDivElement | null>(null);
let view: EditorView | null = null;
const langCompartment = new Compartment();
const themeCompartment = new Compartment();
const readOnlyCompartment = new Compartment();
let suppressingUpdate = false;

const baseTheme = EditorView.theme({
  '&': {
    height: '100%',
    fontSize: '14px',
  },
  '.cm-scroller': {
    fontFamily: 'ui-monospace, SFMono-Regular, Menlo, Monaco, Consolas, monospace',
    lineHeight: '1.65',
    padding: '16px 20px',
  },
  '&.cm-focused': {
    outline: 'none',
  },
});

function getLangExtension(lang: 'markdown' | 'html') {
  return lang === 'markdown' ? markdown() : html();
}

onMounted(() => {
  if (!containerEl.value) return;

  const state = EditorState.create({
    doc: props.modelValue,
    extensions: [
      basicSetup,
      EditorView.lineWrapping,
      baseTheme,
      langCompartment.of(getLangExtension(props.language)),
      themeCompartment.of(props.dark ? oneDark : []),
      readOnlyCompartment.of(EditorState.readOnly.of(Boolean(props.readOnly))),
      EditorView.updateListener.of((update) => {
        if (update.docChanged && !suppressingUpdate) {
          emit('update:modelValue', update.state.doc.toString());
        }
      }),
    ],
  });

  view = new EditorView({
    state,
    parent: containerEl.value,
  });
});

watch(
  () => props.modelValue,
  (nextDoc) => {
    if (!view) return;
    const current = view.state.doc.toString();
    if (current === nextDoc) return;
    suppressingUpdate = true;
    view.dispatch({
      changes: { from: 0, to: current.length, insert: nextDoc },
    });
    suppressingUpdate = false;
  },
);

watch(
  () => props.language,
  (lang) => {
    view?.dispatch({
      effects: langCompartment.reconfigure(getLangExtension(lang)),
    });
  },
);

watch(
  () => props.dark,
  (isDark) => {
    view?.dispatch({
      effects: themeCompartment.reconfigure(isDark ? oneDark : []),
    });
  },
);

watch(
  () => props.readOnly,
  (ro) => {
    view?.dispatch({
      effects: readOnlyCompartment.reconfigure(EditorState.readOnly.of(Boolean(ro))),
    });
  },
);

onBeforeUnmount(() => {
  view?.destroy();
  view = null;
});
</script>

<template>
  <div ref="containerEl" class="h-full w-full overflow-hidden" />
</template>
