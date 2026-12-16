import { useEffect, useImperativeHandle, useRef, type Ref } from "react";
import { basicSetup } from "codemirror";
import { EditorState } from "@codemirror/state";
import { EditorView, keymap } from "@codemirror/view";
import { StreamLanguage } from "@codemirror/language";
import { lua } from "@codemirror/legacy-modes/mode/lua";
import { oneDark } from "@codemirror/theme-one-dark";

export interface LuaEditorHandle {
  selectedCode: () => string | null;
}

interface LuaEditorProps {
  value: string;
  onChange: (next: string) => void;
  onSave?: () => void;
  ref: Ref<LuaEditorHandle>;
  onSelection: (selected: boolean) => void;
}

export function LuaEditor({ value, onChange, onSave, ref, onSelection }: LuaEditorProps) {
  const hostRef = useRef<HTMLDivElement | null>(null);
  const viewRef = useRef<EditorView | null>(null);
  const onChangeRef = useRef(onChange);
  const onSaveRef = useRef(onSave);
  onChangeRef.current = onChange;
  onSaveRef.current = onSave;

  useImperativeHandle(ref, () => ({
    selectedCode: () => {
      const state = viewRef.current?.state;
      if (!state || state.selection.main.empty) return null;
      const { from, to } = state.selection.main;
      // Keep traceback lines aligned with the file, including CRLF documents.
      return "\n".repeat(state.doc.lineAt(from).number - 1) + state.sliceDoc(from, to);
    },
  }), []);

  useEffect(() => {
    if (!hostRef.current) return;
    const state = EditorState.create({
      doc: value,
      extensions: [
        basicSetup,
        StreamLanguage.define(lua),
        oneDark,
        keymap.of([
          {
            key: "Mod-s",
            run: () => {
              onSaveRef.current?.();
              return true;
            },
          },
        ]),
        EditorView.updateListener.of((update) => {
          if (update.selectionSet || update.docChanged) {
            onSelection(!update.state.selection.main.empty);
          }
          if (update.docChanged) {
            onChangeRef.current(update.state.doc.toString());
          }
        }),
      ],
    });
    const view = new EditorView({ state, parent: hostRef.current });
    viewRef.current = view;
    return () => {
      view.destroy();
      viewRef.current = null;
      onSelection(false);
    };
  }, []);

  useEffect(() => {
    const view = viewRef.current;
    if (!view) return;
    const current = view.state.doc.toString();
    if (current !== value) {
      view.dispatch({
        changes: { from: 0, to: current.length, insert: value },
      });
    }
  }, [value]);

  return (
    <div
      ref={hostRef}
      className="h-full w-full overflow-hidden rounded-xl border border-white/[0.08] bg-[#0b0e14] shadow-inner"
    />
  );
}
