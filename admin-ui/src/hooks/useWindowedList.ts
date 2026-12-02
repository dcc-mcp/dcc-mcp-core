import { useCallback, useEffect, useMemo, useState } from 'react';

export interface WindowedListResult<T> {
  visibleItems: T[];
  visibleCount: number;
  totalCount: number;
  hasMore: boolean;
  remainingCount: number;
  loadMore: (step?: number) => void;
  showAll: () => void;
  reset: () => void;
}

/**
 * Bounded windowed slice helper for large admin lists (`logs`, `calls`, `traces`, `tools`).
 *
 * Renders `initialPageSize` items first and loads incremental windows on demand
 * instead of mounting thousands of DOM rows synchronously on initial panel open.
 */
export function useWindowedList<T>(
  items: readonly T[],
  initialPageSize = 100,
): WindowedListResult<T> {
  const safeInitial = Math.max(1, Math.floor(initialPageSize));
  const [limit, setLimit] = useState(safeInitial);

  useEffect(() => {
    setLimit(safeInitial);
  }, [safeInitial]);

  const totalCount = items.length;
  const visibleCount = Math.min(limit, totalCount);
  const visibleItems = useMemo(
    () => items.slice(0, visibleCount),
    [items, visibleCount],
  );
  const hasMore = visibleCount < totalCount;
  const remainingCount = Math.max(0, totalCount - visibleCount);

  const loadMore = useCallback(
    (step = safeInitial) => {
      const increment = Math.max(1, Math.floor(step));
      setLimit((prev) => Math.min(items.length, Math.max(prev, safeInitial) + increment));
    },
    [items.length, safeInitial],
  );

  const showAll = useCallback(() => {
    setLimit(Math.max(safeInitial, items.length));
  }, [items.length, safeInitial]);

  const reset = useCallback(() => {
    setLimit(safeInitial);
  }, [safeInitial]);

  return {
    visibleItems,
    visibleCount,
    totalCount,
    hasMore,
    remainingCount,
    loadMore,
    showAll,
    reset,
  };
}
