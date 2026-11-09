# Spec: QuickAdd

Write `apps/desktop/src/components/QuickAdd.tsx`.

```tsx
export function QuickAdd(props: { onAdded: () => void }): React.JSX.Element
```

- A `form` with `data-testid="quick-add"`: one text `input` (`data-testid="quick-add-input"`, placeholder "Add a goal…", `aria-label="New goal"`, full width, `min-h-12 rounded-xl px-4`, surface colors) and a submit button (`data-testid="quick-add-submit"`, text "Add", primary colors, `min-h-12 px-5 rounded-xl`). Pressing Enter submits (native form submit; call `preventDefault`).
- On submit: trim the text; ignore if empty. `const goal = await api.addGoal(text)`, clear the input, call `props.onAdded()`. Then plan in the background **without awaiting it in the submit handler**:
  - Keep a list of plan jobs in state: `{ goalId: string; title: string; state: "planning" | "done" | "failed"; message: string }`.
  - Add a job with state "planning" and message `Planning "<title>"…`.
  - `api.planGoal(goal.id)` → on success set state "done", message `Planned <n> tasks for "<title>"`, call `props.onAdded()`, and remove the job after 5 seconds. On failure set state "failed", message `Couldn't plan "<title>" yet: <error message>`.
- Render the jobs under the form in `<ul data-testid="plan-jobs">`; each job is `<li data-testid="plan-status" data-state={state}>` with the message. Failed jobs also show a button `data-testid="plan-retry"` ("Retry") that sets the job back to "planning" and calls `api.planGoal` again with the same handling.
- Voice input: if `window.SpeechRecognition` or `window.webkitSpeechRecognition` exists, render a mic button between the input and Add (`data-testid="voice-button"`, `aria-label="Dictate"`, 🎤, `min-h-12 min-w-12 rounded-xl`). Clicking it starts recognition with `lang = navigator.language`, `interimResults = true`, `continuous = false`; each result event replaces the input text with the joined transcripts; show an `aria-pressed={listening}` state and a red ring while listening; clicking again stops it; `onend` clears the listening state. If neither constructor exists, do not render the button. Declare the minimal types you need locally in this file (an interface for the recognition object and its events) and access the constructors via `(window as unknown as { SpeechRecognition?: ...; webkitSpeechRecognition?: ... })` — no `any`.
- Errors from `addGoal` per the conventions.
