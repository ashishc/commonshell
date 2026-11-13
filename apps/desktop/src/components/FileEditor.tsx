import { defaultKeymap, history, historyKeymap, indentWithTab } from "@codemirror/commands";
import {
  bracketMatching,
  foldGutter,
  foldKeymap,
  HighlightStyle,
  indentOnInput,
  LanguageDescription,
  syntaxHighlighting,
} from "@codemirror/language";
import { languages } from "@codemirror/language-data";
import { highlightSelectionMatches, search, searchKeymap } from "@codemirror/search";
import { Compartment, EditorSelection, EditorState } from "@codemirror/state";
import {
  drawSelection,
  EditorView,
  highlightActiveLine,
  highlightActiveLineGutter,
  highlightSpecialChars,
  keymap,
  lineNumbers,
} from "@codemirror/view";
import { tags as t } from "@lezer/highlight";
import { useEffect, useRef } from "react";

// A code editor for one file (CodeMirror 6): line numbers, syntax colours for
// the file's language, find and replace (⌘F), undo, and ⌘S to save. The text
// is kept exactly as on disk: Windows line endings stay Windows line endings.

/** Where to put the cursor: a line (from 1), a column and a length to select. */
export interface Jump {
  line: number;
  column: number;
  len: number;
}

const colours = HighlightStyle.define([
  { tag: [t.keyword, t.operatorKeyword, t.modifier, t.controlKeyword, t.definitionKeyword], color: "var(--syn-keyword)" },
  { tag: [t.string, t.special(t.string), t.regexp, t.character], color: "var(--syn-string)" },
  { tag: [t.number, t.bool, t.null, t.atom], color: "var(--syn-number)" },
  { tag: [t.comment, t.lineComment, t.blockComment, t.docComment], color: "var(--syn-comment)", fontStyle: "italic" },
  { tag: [t.function(t.variableName), t.function(t.propertyName), t.macroName], color: "var(--syn-function)" },
  { tag: [t.typeName, t.className, t.namespace, t.annotation], color: "var(--syn-type)" },
  { tag: [t.propertyName, t.attributeName, t.labelName], color: "var(--syn-property)" },
  { tag: [t.tagName, t.angleBracket], color: "var(--syn-tag)" },
  { tag: t.heading, color: "var(--syn-heading)", fontWeight: "600" },
  { tag: t.strong, fontWeight: "600" },
  { tag: t.emphasis, fontStyle: "italic" },
  { tag: t.link, color: "var(--syn-property)", textDecoration: "underline" },
  { tag: t.invalid, color: "var(--danger)" },
]);

const look = (phone: boolean) =>
  EditorView.theme({
    "&": { height: "100%", fontSize: phone ? "calc(14px * var(--pf-text, 1))" : "calc(12.5px * var(--pf-text, 1))", backgroundColor: "var(--surface)", color: "var(--fg)" },
    ".cm-scroller": { fontFamily: "var(--font-code)", lineHeight: "1.6" },
    ".cm-content": { caretColor: "var(--fg)", padding: "6px 0" },
    ".cm-cursor": { borderLeftColor: "var(--fg)" },
    "&.cm-focused": { outline: "none" },
    ".cm-gutters": { backgroundColor: "var(--surface)", color: "var(--subtle)", border: "none", paddingLeft: "4px" },
    ".cm-activeLine": { backgroundColor: "color-mix(in srgb, var(--raised) 55%, transparent)" },
    ".cm-activeLineGutter": { backgroundColor: "transparent", color: "var(--fg)" },
    ".cm-selectionBackground, &.cm-focused .cm-selectionBackground, ::selection": {
      backgroundColor: "var(--syn-match) !important",
    },
    ".cm-selectionMatch": { backgroundColor: "var(--raised)" },
    ".cm-searchMatch": { backgroundColor: "var(--syn-match)", borderRadius: "2px" },
    ".cm-searchMatch.cm-searchMatch-selected": { outline: "1px solid var(--accent)" },
    ".cm-matchingBracket": { backgroundColor: "var(--raised)", outline: "1px solid var(--line-strong)" },
    ".cm-foldGutter span": { color: "var(--subtle)" },
    ".cm-panels": { backgroundColor: "var(--canvas)", color: "var(--fg)", borderColor: "var(--line)" },
    ".cm-panels.cm-panels-top": { borderBottom: "1px solid var(--line)" },
    ".cm-panel.cm-search": { padding: "6px 8px", fontFamily: "var(--font-ui)", fontSize: phone ? "calc(14px * var(--pf-text, 1))" : "calc(12.5px * var(--pf-text, 1))" },
    ".cm-panel.cm-search input, .cm-panel.cm-search button": { fontSize: "inherit" },
    ".cm-textfield": {
      backgroundColor: "var(--surface)",
      border: "1px solid var(--line-strong)",
      borderRadius: "6px",
      padding: phone ? "6px 8px" : "2px 6px",
      color: "var(--fg)",
    },
    ".cm-button": {
      backgroundImage: "none",
      backgroundColor: "var(--raised)",
      border: "1px solid var(--line)",
      borderRadius: "6px",
      padding: phone ? "6px 10px" : "2px 8px",
      color: "var(--fg)",
    },
    ".cm-panel.cm-search label": { color: "var(--muted)" },
    ".cm-panel.cm-search [name=close]": { color: "var(--subtle)", fontSize: "calc(18px * var(--pf-text, 1))" },
  });

/** The language for a file name, loaded on first use (none for unknown kinds). */
async function languageFor(name: string) {
  const found = LanguageDescription.matchFilename(languages, name);
  return found ? found.load() : null;
}

function select(view: EditorView, jump: Jump) {
  const doc = view.state.doc;
  const line = doc.line(Math.min(Math.max(jump.line, 1), doc.lines));
  const from = Math.min(line.from + jump.column, line.to);
  const to = Math.min(from + jump.len, line.to);
  view.dispatch({
    selection: EditorSelection.range(from, to),
    effects: EditorView.scrollIntoView(from, { y: "center" }),
  });
}

export function FileEditor(props: {
  /** The text it starts with; a different file or a reload mounts a new editor (key it). */
  text: string;
  name: string;
  readOnly: boolean;
  phone: boolean;
  jump?: Jump | null;
  onChange: (text: string) => void;
  onSave: () => void;
}): React.JSX.Element {
  const host = useRef<HTMLDivElement>(null);
  const view = useRef<EditorView | null>(null);
  // The latest callbacks, without remaking the editor.
  const on = useRef(props);
  on.current = props;

  useEffect(() => {
    const lang = new Compartment();
    const editable = new Compartment();
    const state = EditorState.create({
      doc: props.text,
      extensions: [
        // Only Windows endings when the file has them; otherwise any ending reads as one.
        ...(props.text.includes("\r\n") ? [EditorState.lineSeparator.of("\r\n")] : []),
        lineNumbers(),
        highlightActiveLineGutter(),
        highlightSpecialChars(),
        history(),
        foldGutter(),
        drawSelection(),
        indentOnInput(),
        bracketMatching(),
        highlightActiveLine(),
        highlightSelectionMatches(),
        search({ top: true }),
        syntaxHighlighting(colours),
        look(props.phone),
        ...(props.phone ? [EditorView.lineWrapping] : []),
        lang.of([]),
        editable.of([EditorState.readOnly.of(props.readOnly), EditorView.editable.of(!props.readOnly)]),
        keymap.of([
          { key: "Mod-s", preventDefault: true, run: () => (on.current.onSave(), true) },
          ...defaultKeymap,
          ...historyKeymap,
          ...searchKeymap,
          ...foldKeymap,
          indentWithTab,
        ]),
        EditorView.updateListener.of((u) => {
          if (u.docChanged) on.current.onChange(u.state.doc.toString());
        }),
        EditorView.contentAttributes.of({ "data-testid": "file-editor-text", spellcheck: "false", autocapitalize: "off" }),
      ],
    });
    const v = new EditorView({ state, parent: host.current! });
    view.current = v;
    if (props.jump) {
      select(v, props.jump);
      // On the Mac, ready to type at the match (on a phone that would pop up the keyboard).
      if (!props.phone) v.focus();
    }
    let alive = true;
    void languageFor(props.name).then((l) => {
      if (alive && l) v.dispatch({ effects: lang.reconfigure(l) });
    });
    return () => {
      alive = false;
      v.destroy();
      view.current = null;
    };
    // A new file or a reload is a new editor (the parent keys it); see `text`.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  // A search result in the same file moves the cursor without a reload.
  useEffect(() => {
    if (!view.current || !props.jump) return;
    select(view.current, props.jump);
    if (!props.phone) view.current.focus();
  }, [props.jump]);

  return <div ref={host} data-testid="file-editor" className="h-full min-h-0 overflow-hidden" />;
}
