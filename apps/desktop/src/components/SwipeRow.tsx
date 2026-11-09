import { useState, useRef, useCallback } from 'react';

export function SwipeRow(props: {
  onSwipeRight: () => void;
  onSwipeLeft: () => void;
  children: React.ReactNode;
  rowProps?: React.HTMLAttributes<HTMLDivElement> & Record<`data-${string}`, string>;
}): React.JSX.Element {
  const [dx, setDx] = useState(0);
  const [isDragging, setIsDragging] = useState(false);
  const dragStartX = useRef(0);
  const dragStartY = useRef(0);
  const dragCancel = useRef(false);
  const rowRef = useRef<HTMLDivElement>(null);

  const handlePointerDown = useCallback((e: React.PointerEvent) => {
    // Taps on the row's buttons are clicks, not the start of a swipe.
    if ((e.target as HTMLElement).closest('button')) return;
    dragStartX.current = e.clientX;
    dragStartY.current = e.clientY;
    dragCancel.current = false;
    setIsDragging(true);
  }, []);

  const handlePointerMove = useCallback((e: React.PointerEvent) => {
    if (!isDragging || dragCancel.current) return;

    const dx = e.clientX - dragStartX.current;
    const dy = e.clientY - dragStartY.current;

    if (Math.abs(dy) > 10 && Math.abs(dx) < Math.abs(dy)) {
      dragCancel.current = true;
      setIsDragging(false);
      return;
    }

    // Capture only once it is clearly a horizontal drag, so the row keeps
    // getting moves if the finger leaves it, while plain taps stay clicks.
    if (Math.abs(dx) > 10 && !rowRef.current?.hasPointerCapture(e.pointerId)) {
      rowRef.current?.setPointerCapture(e.pointerId);
    }
    setDx(dx);
  }, [isDragging]);

  const handlePointerUp = useCallback(() => {
    if (!isDragging) return;
    setIsDragging(false);

    if (dx > 80) {
      props.onSwipeRight();
    } else if (dx < -80) {
      props.onSwipeLeft();
    }

    setDx(0);
  }, [dx, props]);

  const handlePointerCancel = useCallback(() => {
    setIsDragging(false);
    setDx(0);
  }, []);

  const leftLayer = dx > 0 ? (
    <div
      className="absolute left-0 top-0 h-full w-1/2 bg-green-600 text-white flex items-center justify-center"
      data-testid="swipe-left"
    >
      Done
    </div>
  ) : null;

  const rightLayer = dx < 0 ? (
    <div
      className="absolute right-0 top-0 h-full w-1/2 bg-amber-500 text-white flex items-center justify-center"
      data-testid="swipe-right"
    >
      Blocked
    </div>
  ) : null;

  return (
    <div
      ref={rowRef}
      {...props.rowProps}
      className={`relative overflow-hidden rounded-xl ${props.rowProps?.className || ''}`}
      onPointerDown={handlePointerDown}
      onPointerMove={handlePointerMove}
      onPointerUp={handlePointerUp}
      onPointerCancel={handlePointerCancel}
    >
      {leftLayer}
      {rightLayer}
      <div
        style={{ transform: `translateX(${dx}px)`, touchAction: 'pan-y' }}
        className={`bg-white dark:bg-zinc-900 ${isDragging ? '' : 'transition-transform duration-300'}`}
      >
        {props.children}
      </div>
    </div>
  );
}
