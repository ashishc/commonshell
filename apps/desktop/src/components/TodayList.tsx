import { useState, useEffect, useCallback } from 'react';
import type { TodayTask } from '../types';
import { api } from '../api';
import { SwipeRow } from './SwipeRow';

export function TodayList(props: { refreshKey: number }): React.JSX.Element {
  const [tasks, setTasks] = useState<TodayTask[]>([]);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const [actionInProgress, setActionInProgress] = useState<string | null>(null);

  const loadTasks = useCallback(async () => {
    try {
      const data = await api.today();
      setTasks(data);
      setError(null);
    } catch (err) {
      setError(err instanceof Error ? err.message : 'Failed to load tasks');
    } finally {
      setLoading(false);
    }
  }, []);

  useEffect(() => {
    loadTasks();
  }, [props.refreshKey, loadTasks]);

  const handleComplete = useCallback(async (taskId: string) => {
    if (actionInProgress === taskId) return;
    setActionInProgress(taskId);

    try {
      const result = await api.completeTask(taskId, 'pass');
      if (result.learned.length > 0) {
        const toast = document.createElement('div');
        toast.dataset.testid = 'learned-toast';
        toast.setAttribute('role', 'status');
        toast.className = 'fixed bottom-24 left-1/2 -translate-x-1/2 bg-zinc-800 text-white px-4 py-2 rounded shadow-lg';
        toast.textContent = `Learned: ${result.learned[0].trigger}`;
        document.body.appendChild(toast);

        setTimeout(() => {
          toast.remove();
        }, 4000);
      }
      await loadTasks();
    } catch (err) {
      setError(err instanceof Error ? err.message : 'Failed to complete task');
    } finally {
      setActionInProgress(null);
    }
  }, [actionInProgress, loadTasks]);

  const handleBlock = useCallback(async (taskId: string) => {
    if (actionInProgress === taskId) return;
    setActionInProgress(taskId);

    try {
      await api.setStatus(taskId, 'blocked');
      await loadTasks();
    } catch (err) {
      setError(err instanceof Error ? err.message : 'Failed to block task');
    } finally {
      setActionInProgress(null);
    }
  }, [actionInProgress, loadTasks]);

  if (error) {
    return (
      <div className="bg-zinc-50 dark:bg-zinc-950 p-4 rounded-lg">
        <p role="alert" data-testid="error" className="text-red-600 dark:text-red-400">
          {error}
        </p>
      </div>
    );
  }

  if (loading && tasks.length === 0) {
    return (
      <div className="flex justify-center items-center h-24">
        <p>Loading…</p>
      </div>
    );
  }

  if (tasks.length === 0) {
    return (
      <p data-testid="empty-today" className="text-zinc-500 dark:text-zinc-400 text-center py-12">
        Nothing to do. Add a goal above.
      </p>
    );
  }

  return (
    <ul data-testid="today-list" className="flex flex-col gap-2">
      {tasks.map(task => (
        <li key={task.id}>
          <SwipeRow
            rowProps={{
              'data-testid': 'task-row',
              'data-task-id': task.id,
              'data-status': task.status,
            }}
            onSwipeRight={() => handleComplete(task.id)}
            onSwipeLeft={() => handleBlock(task.id)}
          >
            <div className="flex items-center justify-between min-h-16 px-4 py-3">
              <div>
                <p data-testid="task-title" className="font-medium">
                  {task.title}
                </p>
                <p className="text-zinc-500 dark:text-zinc-400 text-[length:calc(0.875rem*var(--cs-text,1))] leading-[calc(1.25rem*var(--cs-text,1))]">
                  {task.parent_title ? `${task.goal_title} › ${task.parent_title}` : task.goal_title}
                  {task.estimate_minutes !== null && ` · ~${task.estimate_minutes} min`}
                </p>
                {task.status === 'in_progress' && (
                  <span className="mt-1 inline-block bg-indigo-600 text-white text-[length:calc(0.75rem*var(--cs-text,1))] leading-[calc(1rem*var(--cs-text,1))] px-2 py-0.5 rounded">
                    In progress
                  </span>
                )}
              </div>
              <div className="flex gap-2">
                <button
                  data-testid="done-button"
                  aria-label="Mark done"
                  onClick={() => handleComplete(task.id)}
                  disabled={actionInProgress === task.id}
                  className={`min-h-12 min-w-12 rounded-xl text-[length:calc(1.125rem*var(--cs-text,1))] leading-[calc(1.75rem*var(--cs-text,1))] ${actionInProgress === task.id ? 'opacity-50' : 'bg-green-600 hover:bg-green-500 text-white'}`}
                >
                  ✓
                </button>
                <button
                  data-testid="block-button"
                  aria-label="Mark blocked"
                  onClick={() => handleBlock(task.id)}
                  disabled={actionInProgress === task.id}
                  className={`min-h-12 min-w-12 rounded-xl text-[length:calc(1.125rem*var(--cs-text,1))] leading-[calc(1.75rem*var(--cs-text,1))] ${actionInProgress === task.id ? 'opacity-50' : 'bg-amber-500 hover:bg-amber-400 text-white'}`}
                >
                  ⊘
                </button>
              </div>
            </div>
          </SwipeRow>
        </li>
      ))}
    </ul>
  );
}
