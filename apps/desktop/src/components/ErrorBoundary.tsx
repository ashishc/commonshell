import { Component, type ErrorInfo, type ReactNode } from "react";

/**
 * Catches a render or effect error below it, so one broken part shows its error
 * instead of the whole window going blank (React unmounts the tree otherwise).
 * `resetKey` clears the error when it changes, e.g. when another tab is opened.
 */
export class ErrorBoundary extends Component<
  { children: ReactNode; label: string; resetKey?: string; onReload?: () => void },
  { error: Error | null }
> {
  state: { error: Error | null } = { error: null };

  static getDerivedStateFromError(error: Error): { error: Error } {
    return { error };
  }

  componentDidCatch(error: Error, info: ErrorInfo): void {
    console.error(`[${this.props.label}]`, error, info.componentStack);
  }

  componentDidUpdate(prev: { resetKey?: string }): void {
    if (this.state.error && prev.resetKey !== this.props.resetKey) this.setState({ error: null });
  }

  render(): ReactNode {
    const { error } = this.state;
    if (!error) return this.props.children;
    return (
      <div role="alert" data-testid="error-boundary" className="flex h-full flex-col gap-3 bg-canvas p-6 text-fg">
        <h2 className="text-[length:calc(15px*var(--cs-text,1))] font-semibold">{this.props.label} stopped</h2>
        <p className="text-[length:calc(13px*var(--cs-text,1))] text-dim">
          Something failed while showing this part. Copy the message below into a bug report.
        </p>
        <pre className="max-h-64 overflow-auto rounded-md bg-raised p-3 font-mono text-[length:calc(12px*var(--cs-text,1))] whitespace-pre-wrap text-danger">
          {error.message}
          {error.stack ? `\n${error.stack.split("\n").slice(1, 6).join("\n")}` : ""}
        </pre>
        <div>
          <button
            type="button"
            onClick={() => (this.props.onReload ? this.props.onReload() : this.setState({ error: null }))}
            className="rounded-md border border-line bg-raised px-3 py-1.5 text-[length:calc(13px*var(--cs-text,1))] text-fg hover:bg-line"
          >
            Try again
          </button>
        </div>
      </div>
    );
  }
}
