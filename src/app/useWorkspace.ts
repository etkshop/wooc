"use client";

import { useLayoutEffect, useRef, useCallback, useEffect } from "react";
import type { ImperativePanelGroupHandle } from "react-resizable-panels";

export function useWorkspace(width: number, focused: boolean, ready: boolean, persist: (sizes: number[]) => void, initial?: number[]) {
  const groupRef = useRef<ImperativePanelGroupHandle>(null);
  const normal = useRef<number[] | undefined>(initial);
  const wasFocused = useRef(false);
  const restoring = useRef(false);
  const timer = useRef<ReturnType<typeof setTimeout> | null>(null);
  useEffect(() => () => { if (timer.current !== null) clearTimeout(timer.current); }, []);
  const persistRef = useRef(persist);
  persistRef.current = persist;

  const onLayout = useCallback((sizes: number[]) => {
    if (focused || wasFocused.current || restoring.current) return;
    if (sizes.length !== 3 || sizes[1] < 1) return;
    normal.current = [...sizes];
    if (timer.current !== null) clearTimeout(timer.current);
    const snapshot = [...sizes];
    timer.current = setTimeout(() => { timer.current = null; persistRef.current(snapshot); }, 250);
  }, [focused]);

  useLayoutEffect(() => {
    const group = groupRef.current;
    if (!ready || !group) return;
    if (focused) {
      if (!wasFocused.current) {
        const current = group.getLayout();
        if (!normal.current && current[1] > 1) normal.current = [...current];
        if (!normal.current && initial) normal.current = [...initial];
        wasFocused.current = true;
      }
      const rail = 44 / Math.max(width, 800) * 100;
      group.setLayout([rail, 0, 100 - rail]);
    } else if (wasFocused.current) {
      restoring.current = true;
      try {
        group.setLayout(normal.current ?? [20, 30, 50]);
      } finally {
        wasFocused.current = false;
        restoring.current = false;
      }
    }
  }, [width, focused, ready, initial]);

  return { groupRef, onLayout };
}
