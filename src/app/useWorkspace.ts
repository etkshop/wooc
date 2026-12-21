"use client";

import { useLayoutEffect, useRef, useCallback, useEffect } from "react";
import type { ImperativePanelGroupHandle } from "react-resizable-panels";

export function useWorkspace(width: number, focused: boolean, ready: boolean, persist: (sizes: number[]) => void, initial?: number[], suspended = false) {
  const groupRef = useRef<ImperativePanelGroupHandle>(null);
  const normal = useRef<number[] | undefined>(initial);
  const wasFocused = useRef(false);
  const wasSuspended = useRef(suspended);
  const restoring = useRef(false);
  const timer = useRef<ReturnType<typeof setTimeout> | null>(null);
  const cancelPending = useCallback(() => {
    if (timer.current !== null) {
      clearTimeout(timer.current);
      timer.current = null;
    }
  }, []);
  useEffect(() => cancelPending, [cancelPending]);
  const persistRef = useRef(persist);
  persistRef.current = persist;
  useEffect(() => {
    if (initial && initial.length === 3 && initial.every((v) => Number.isFinite(v) && v >= 0)) {
      normal.current = [...initial];
    }
  }, [initial]);

  const onLayout = useCallback((sizes: number[]) => {
    if (suspended || wasSuspended.current || focused || wasFocused.current || restoring.current) return;
    if (sizes.length !== 3 || sizes[1] < 1) return;
    normal.current = [...sizes];
    cancelPending();
    const snapshot = [...sizes];
    timer.current = setTimeout(() => { timer.current = null; persistRef.current(snapshot); }, 250);
  }, [focused, suspended, cancelPending]);

  // Apply normal (non-focus) panel sizes immediately and cancel any stale debounce.
  // Persistence is performed by the caller through the same serialized save queue.
  const applyLayout = useCallback((sizes: number[]) => {
    if (sizes.length !== 3 || sizes.some((v) => !Number.isFinite(v) || v < 0)) return;
    cancelPending();
    normal.current = [...sizes];
    if (suspended || wasSuspended.current || focused || wasFocused.current || restoring.current) return;
    restoring.current = true;
    try {
      groupRef.current?.setLayout(sizes);
    } finally {
      restoring.current = false;
    }
  }, [cancelPending, focused, suspended]);

  useLayoutEffect(() => {
    // CRM has a fixed navigation rail and never participates in mail panel sizing.
    if (suspended) { wasSuspended.current = true; return; }
    const group = groupRef.current;
    if (!ready || !group) return;
    const returningToMail = wasSuspended.current;
    wasSuspended.current = false;
    if (focused) {
      if (!wasFocused.current) {
        const current = group.getLayout();
        if (!normal.current && current[1] > 1) normal.current = [...current];
        if (!normal.current && initial) normal.current = [...initial];
        wasFocused.current = true;
      }
      cancelPending();
      const rail = 44 / Math.max(width, 800) * 100;
      restoring.current = true;
      try {
        group.setLayout([rail, 0, 100 - rail]);
      } finally {
        restoring.current = false;
      }
    } else if (wasFocused.current || returningToMail) {
      cancelPending();
      restoring.current = true;
      try {
        group.setLayout(normal.current ?? [20, 30, 50]);
      } finally {
        wasFocused.current = false;
        restoring.current = false;
      }
    }
  }, [width, focused, ready, initial, suspended, cancelPending]);

  return { groupRef, onLayout, applyLayout, cancelPending };
}
