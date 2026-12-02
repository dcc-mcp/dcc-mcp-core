import { act, renderHook } from '@testing-library/react';
import { describe, expect, it } from 'vitest';
import { useWindowedList } from './useWindowedList';

describe('useWindowedList', () => {
  it('slices items to initial page size and supports loadMore/showAll/reset', () => {
    const items = Array.from({ length: 250 }, (_, i) => i + 1);
    const { result, rerender } = renderHook(
      ({ data, pageSize }) => useWindowedList(data, pageSize),
      { initialProps: { data: items, pageSize: 50 } },
    );

    expect(result.current.totalCount).toBe(250);
    expect(result.current.visibleCount).toBe(50);
    expect(result.current.hasMore).toBe(true);
    expect(result.current.remainingCount).toBe(200);
    expect(result.current.visibleItems[0]).toBe(1);
    expect(result.current.visibleItems[49]).toBe(50);

    act(() => {
      result.current.loadMore(75);
    });
    expect(result.current.visibleCount).toBe(125);
    expect(result.current.remainingCount).toBe(125);

    act(() => {
      result.current.showAll();
    });
    expect(result.current.visibleCount).toBe(250);
    expect(result.current.hasMore).toBe(false);

    // Shrinking input adjusts clamped visibleCount safely.
    rerender({ data: items.slice(0, 30), pageSize: 50 });
    expect(result.current.totalCount).toBe(30);
    expect(result.current.visibleCount).toBe(30);
    expect(result.current.hasMore).toBe(false);

    // Growing back after reset shows bounded window again.
    act(() => {
      result.current.reset();
    });
    rerender({ data: items, pageSize: 50 });
    expect(result.current.visibleCount).toBe(50);
    expect(result.current.hasMore).toBe(true);
  });
});
