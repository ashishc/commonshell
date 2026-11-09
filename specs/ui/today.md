# Spec: SwipeRow and TodayList

Write two files.

## `apps/desktop/src/components/SwipeRow.tsx`

```tsx
export function SwipeRow(props: {
  onSwipeRight: () => void;   // complete
  onSwipeLeft: () => void;    // block
  children: React.ReactNode;
  rowProps?: React.HTMLAttributes<HTMLDivElement> & Record<`data-${string}`, string>;
}): React.JSX.Element
```

- Outer `div` is `relative overflow-hidden rounded-xl` and receives `rowProps`.
- Behind the content, two absolutely positioned layers: left side green (`bg-green-600`) with white text "Done", right side amber (`bg-amber-500`) with white text "Blocked". Show the green layer only while dragging right (dx > 0) and the amber one only while dragging left.
- The foreground `div` (surface colors from the conventions) moves with `style={{ transform: `translateX(${dx}px)` }}` and has `touch-action: pan-y` (style `touchAction: "pan-y"`).
- Pointer handling on the foreground: on `pointerdown` remember startX/startY and call `setPointerCapture`; on `pointermove` set `dx = clientX - startX`, but if the vertical distance exceeds 10 px before the horizontal distance does, cancel the drag (vertical scroll); on `pointerup`/`pointercancel`: if dx > 80 call `onSwipeRight()`, if dx < -80 call `onSwipeLeft()`; then animate back to 0 (`transition-transform` only when not dragging).

## `apps/desktop/src/components/TodayList.tsx`

```tsx
export function TodayList(props: { refreshKey: number }): React.JSX.Element
```

- On mount and whenever `refreshKey` changes, load `api.today()`; keep the tasks in state. Show "Loading…" during the first load only.
- Render `<ul data-testid="today-list" className="flex flex-col gap-2">`; each task is an `li` containing a `SwipeRow` with `rowProps={{ "data-testid": "task-row", "data-task-id": task.id, "data-status": task.status }}`.
- Row content (a flex row, `min-h-16 px-4 py-3`):
  - Left: title in `<p data-testid="task-title" className="font-medium">`; under it a muted small line: `goal_title`, or `goal_title › parent_title` when `parent_title` is set, plus ` · ~N min` when `estimate_minutes` is set. If `task.status === "in_progress"` show a small indigo "In progress" label.
  - Right: two square 48 px buttons: `data-testid="done-button"` `aria-label="Mark done"` showing ✓ (green), and `data-testid="block-button"` `aria-label="Mark blocked"` showing ⊘ (amber).
- Swipe right or the done button: `await api.completeTask(task.id, "pass")`, then reload the list. If the response's `learned` array is not empty, show a toast `<div data-testid="learned-toast" role="status">Learned: {learned[0].trigger}</div>` (fixed near the bottom, above the tab bar: `fixed bottom-24 left-1/2 -translate-x-1/2`) for 4 seconds.
- Swipe left or the block button: `await api.setStatus(task.id, "blocked")`, then reload.
- While an action for a task is running, ignore further actions on that task.
- Empty list (after loading): `<p data-testid="empty-today">Nothing to do. Add a goal above.</p>` (muted, centered, `py-12`).
- Errors per the conventions.
