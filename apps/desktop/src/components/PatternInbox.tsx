import { useState, useEffect } from 'react';
import type { Pattern } from '../types';
import { api } from '../api';

export function PatternInbox(props: { onChanged?: () => void }): React.JSX.Element {
  const [pendingPatterns, setPendingPatterns] = useState<Pattern[]>([]);
  const [approvedPatterns, setApprovedPatterns] = useState<Pattern[]>([]);
  const [error, setError] = useState<string | null>(null);
  const [editingPatternId, setEditingPatternId] = useState<string | null>(null);
  const [editTrigger, setEditTrigger] = useState<string>('');
  const [editGuidance, setEditGuidance] = useState<string>('');

  const reload = async () => {
    const [pending, approved] = await Promise.all([api.patterns(['pending']), api.patterns(['approved'])]);
    setPendingPatterns(pending);
    setApprovedPatterns(approved);
    setError(null);
  };

  useEffect(() => {
    reload().catch((err) => setError(err instanceof Error ? err.message : 'Failed to load patterns'));
  }, []);

  const handleApprove = async (id: string) => {
    try {
      await api.patternAction(id, 'approve');
      await reload();
      props.onChanged?.();
    } catch (err) {
      setError(err instanceof Error ? err.message : 'Failed to approve pattern');
    }
  };

  const handleReject = async (id: string) => {
    try {
      await api.patternAction(id, 'reject');
      await reload();
      props.onChanged?.();
    } catch (err) {
      setError(err instanceof Error ? err.message : 'Failed to reject pattern');
    }
  };

  const handleEdit = (pattern: Pattern) => {
    setEditingPatternId(pattern.id);
    setEditTrigger(pattern.trigger);
    setEditGuidance(pattern.guidance);
  };

  const handleSaveEdit = async (id: string) => {
    try {
      await api.editPattern(id, { trigger: editTrigger, guidance: editGuidance });
      await reload();
      setEditingPatternId(null);
      props.onChanged?.();
    } catch (err) {
      setError(err instanceof Error ? err.message : 'Failed to save pattern');
    }
  };

  const handleCancelEdit = () => {
    setEditingPatternId(null);
  };

  const handleDelete = async (id: string) => {
    try {
      await api.patternAction(id, 'delete');
      await reload();
      props.onChanged?.();
    } catch (err) {
      setError(err instanceof Error ? err.message : 'Failed to delete pattern');
    }
  };

  return (
    <div>
      {error && (
        <p
          role="alert"
          data-testid="error"
          className="text-red-600 dark:text-red-400 mb-4"
        >
          {error}
        </p>
      )}

      {/* Pending Patterns Section */}
      <section className="mb-8">
        <h2 className="text-[length:calc(1.25rem*var(--pf-text,1))] leading-[calc(1.75rem*var(--pf-text,1))] font-bold mb-2 flex items-center">
          Pattern inbox
          <span className="ml-2 text-zinc-500 dark:text-zinc-400">
            ({pendingPatterns.length})
          </span>
        </h2>
        {pendingPatterns.length > 0 ? (
          pendingPatterns.map((p) => (
            <article
              key={p.id}
              data-testid="pattern-card"
              data-pattern-id={p.id}
              className="bg-white dark:bg-zinc-900 rounded-xl p-4 border border-zinc-200 dark:border-zinc-800 mb-4"
            >
              {editingPatternId === p.id ? (
                <div>
                  <textarea
                    data-testid="edit-trigger"
                    value={editTrigger}
                    onChange={(e) => setEditTrigger(e.target.value)}
                    className="w-full p-2 mb-2 rounded-lg border border-zinc-300 bg-white text-zinc-900 dark:border-zinc-700 dark:bg-zinc-950 dark:text-zinc-100"
                  />
                  <textarea
                    data-testid="edit-guidance"
                    value={editGuidance}
                    onChange={(e) => setEditGuidance(e.target.value)}
                    className="w-full p-2 mb-2 rounded-lg border border-zinc-300 bg-white text-zinc-900 dark:border-zinc-700 dark:bg-zinc-950 dark:text-zinc-100"
                  />
                  <div className="flex space-x-2">
                    <button
                      data-testid="edit-save"
                      onClick={() => handleSaveEdit(p.id)}
                      className="min-h-12 flex-1 rounded-lg bg-indigo-600 text-white hover:bg-indigo-500"
                    >
                      Save
                    </button>
                    <button
                      data-testid="edit-cancel"
                      onClick={handleCancelEdit}
                      className="min-h-12 flex-1 rounded-lg border border-zinc-300 dark:border-zinc-700 text-zinc-800 dark:text-zinc-200"
                    >
                      Cancel
                    </button>
                  </div>
                </div>
              ) : (
                <>
                  <p data-testid="pattern-trigger" className="font-medium">
                    When {p.trigger}
                  </p>
                  <p data-testid="pattern-guidance">
                    {p.guidance}
                  </p>
                  <p className="text-zinc-500 dark:text-zinc-400 text-[length:calc(0.875rem*var(--pf-text,1))] leading-[calc(1.25rem*var(--pf-text,1))] mt-2">
                    {[
                      p.scope !== 'global' ? `${p.scope}: ${p.scope_value}` : null,
                      `${Math.round(p.confidence * 100)}% confidence`,
                      p.origin === 'learned' ? 'learned' : 'yours',
                    ].filter(Boolean).join(' · ')}
                  </p>
                  <div className="flex space-x-2 mt-4">
                    <button
                      data-testid="pattern-approve"
                      onClick={() => handleApprove(p.id)}
                      className="min-h-12 flex-1 rounded-lg bg-green-600 text-white hover:bg-green-500"
                    >
                      Approve
                    </button>
                    <button
                      data-testid="pattern-edit"
                      onClick={() => handleEdit(p)}
                      className="min-h-12 flex-1 rounded-lg border border-zinc-300 dark:border-zinc-700 text-zinc-800 dark:text-zinc-200"
                    >
                      Edit
                    </button>
                    <button
                      data-testid="pattern-reject"
                      onClick={() => handleReject(p.id)}
                      className="min-h-12 flex-1 rounded-lg border border-red-500 text-red-600 hover:bg-red-50 dark:hover:bg-red-950"
                    >
                      Reject
                    </button>
                  </div>
                </>
              )}
            </article>
          ))
        ) : (
          <p data-testid="inbox-empty" className="text-zinc-500 dark:text-zinc-400">
            No new patterns to review.
          </p>
        )}
      </section>

      {/* Approved Patterns Section */}
      <section>
        <h2 className="text-[length:calc(1.25rem*var(--pf-text,1))] leading-[calc(1.75rem*var(--pf-text,1))] font-bold mb-2 flex items-center">
          Approved
          <span className="ml-2 text-zinc-500 dark:text-zinc-400">
            ({approvedPatterns.length})
          </span>
        </h2>
        <ul className="space-y-2">
          {approvedPatterns.map((p) => (
            <li
              key={p.id}
              data-testid="approved-pattern"
              data-pattern-id={p.id}
              className="bg-white dark:bg-zinc-900 rounded-xl p-4 border border-zinc-200 dark:border-zinc-800 flex justify-between items-center"
            >
              <span>
                When {p.trigger}: {p.guidance}
              </span>
              <button
                data-testid="pattern-delete"
                aria-label="Delete pattern"
                onClick={() => handleDelete(p.id)}
                className="min-h-12 shrink-0 rounded-lg border border-red-500 px-3 text-[length:calc(0.875rem*var(--pf-text,1))] leading-[calc(1.25rem*var(--pf-text,1))] text-red-600 hover:bg-red-50 dark:hover:bg-red-950"
              >
                Delete
              </button>
            </li>
          ))}
        </ul>
      </section>
    </div>
  );
}
