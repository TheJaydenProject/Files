import { Component, type ReactNode } from "react";
import "./crash-boundary.css";

interface CrashBoundaryProps {
  children: ReactNode;
  /** What takes the page's place after a crash: the window's exit questions, so a close
   * still asks with what Files is busy with. */
  fallback: ReactNode;
  /** A line of the window's own after the notice: what closing it does. */
  note?: string;
}

/**
 * Keeps a window able to close when its page crashes (review B-15): the crashed part
 * unmounts (its listeners tell Rust they stopped), a line saying so takes its place, and
 * `fallback` listens for the exit questions again.
 */
export class CrashBoundary extends Component<
  CrashBoundaryProps,
  { hasCrashed: boolean }
> {
  state = { hasCrashed: false };

  static getDerivedStateFromError(): { hasCrashed: boolean } {
    return { hasCrashed: true };
  }

  componentDidCatch(error: unknown): void {
    console.error("this window's page crashed", error);
  }

  render(): ReactNode {
    if (!this.state.hasCrashed) return this.props.children;
    return (
      <main className="crashed">
        <p role="alert">
          Files hit a problem in this window. Close it and open it again: your
          other windows and their work are untouched.
        </p>
        {this.props.note !== undefined && <p>{this.props.note}</p>}
        {this.props.fallback}
      </main>
    );
  }
}
