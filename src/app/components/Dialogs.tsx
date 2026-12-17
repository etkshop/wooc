"use client";

import {
  createContext,
  useCallback,
  useContext,
  useEffect,
  useMemo,
  useRef,
  useState,
} from "react";
import {
  AlertCircle,
  AlertTriangle,
  CheckCircle2,
  Info,
  X,
} from "lucide-react";

export type DialogTone = "success" | "error" | "warning" | "info";

export interface PromptOptions {
  title: string;
  message?: string;
  label?: string;
  initialValue?: string;
  placeholder?: string;
  confirmLabel?: string;
  cancelLabel?: string;
  inputType?: "text" | "color";
  validate?: (value: string) => string | null;
}

export interface ConfirmOptions {
  title: string;
  message?: string;
  confirmLabel?: string;
  cancelLabel?: string;
  danger?: boolean;
}

export interface AlertOptions {
  title: string;
  message?: string;
  confirmLabel?: string;
  tone?: DialogTone;
}

export interface UnsavedOptions {
  title: string;
  message?: string;
  saveLabel?: string;
  discardLabel?: string;
  cancelLabel?: string;
}

export type UnsavedChoice = "save" | "discard" | "cancel";

export interface ToastOptions {
  tone?: DialogTone;
  persistent?: boolean;
  duration?: number;
}

export interface DialogsApi {
  promptText: (options: PromptOptions) => Promise<string | null>;
  confirm: (options: ConfirmOptions) => Promise<boolean>;
  confirmUnsaved: (options: UnsavedOptions) => Promise<UnsavedChoice>;
  alert: (options: AlertOptions) => Promise<void>;
  notify: (message: string, tone?: DialogTone, options?: ToastOptions) => number;
  dismiss: (id: number) => void;
}

type DialogRequest =
  | { id: number; kind: "prompt"; options: PromptOptions; resolve: (value: string | null) => void }
  | { id: number; kind: "confirm"; options: ConfirmOptions; resolve: (value: boolean) => void }
  | { id: number; kind: "unsaved"; options: UnsavedOptions; resolve: (value: UnsavedChoice) => void }
  | { id: number; kind: "alert"; options: AlertOptions; resolve: () => void };

interface ToastItem {
  id: number;
  message: string;
  tone: DialogTone;
  persistent: boolean;
}

const DialogContext = createContext<DialogsApi | null>(null);

export function useDialogs(): DialogsApi {
  const context = useContext(DialogContext);
  if (!context) throw new Error("useDialogs must be used inside DialogProvider");
  return context;
}

const toneIcon: Record<DialogTone, typeof Info> = {
  success: CheckCircle2,
  error: AlertCircle,
  warning: AlertTriangle,
  info: Info,
};

const toneClass: Record<DialogTone, string> = {
  success: "text-[var(--success)]",
  error: "text-[var(--error)]",
  warning: "text-[var(--warning)]",
  info: "text-[var(--accent)]",
};

function focusable(container: HTMLElement | null): HTMLElement[] {
  if (!container) return [];
  return Array.from(
    container.querySelectorAll<HTMLElement>(
      'button:not([disabled]), input:not([disabled]), select:not([disabled]), textarea:not([disabled]), a[href], [tabindex]:not([tabindex="-1"])',
    ),
  ).filter((el) => el.offsetParent !== null || el === document.activeElement);
}

function DialogView({
  request,
  onFinish,
}: {
  request: DialogRequest;
  onFinish: (request: DialogRequest, result: string | null | boolean | UnsavedChoice) => void;
}) {
  const dialogRef = useRef<HTMLDialogElement>(null);
  const inputRef = useRef<HTMLInputElement>(null);
  const confirmRef = useRef<HTMLButtonElement>(null);
  const cancelRef = useRef<HTMLButtonElement>(null);
  const returnFocus = useRef<HTMLElement | null>(null);
  const initial = request.kind === "prompt" ? request.options.initialValue ?? "" : "";
  const [value, setValue] = useState(initial);
  const [error, setError] = useState("");
  const titleId = `app-dialog-title-${request.id}`;
  const messageId = request.options.message ? `app-dialog-message-${request.id}` : undefined;

  useEffect(() => {
    returnFocus.current = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    const dialog = dialogRef.current;
    if (dialog && !dialog.open) {
      if (typeof dialog.showModal === "function") dialog.showModal();
      else dialog.setAttribute("open", "");
    }
    const timer = window.requestAnimationFrame(() => {
      if (request.kind === "prompt") inputRef.current?.focus();
      else if (request.kind === "unsaved") cancelRef.current?.focus();
      else confirmRef.current?.focus();
    });
    return () => {
      window.cancelAnimationFrame(timer);
      if (dialog?.open) dialog.close();
      const previous = returnFocus.current;
      if (previous && document.contains(previous)) {
        window.requestAnimationFrame(() => {
          if (!document.querySelector('dialog[data-app-dialog="true"][open]')) previous.focus();
        });
      }
    };
  }, [request.id, request.kind]);

  const cancel = () => {
    if (request.kind === "prompt") onFinish(request, null);
    else if (request.kind === "confirm") onFinish(request, false);
    else if (request.kind === "unsaved") onFinish(request, "cancel");
    else onFinish(request, null);
  };

  const accept = () => {
    if (request.kind === "prompt") {
      const nextError = request.options.validate?.(value) ?? null;
      if (nextError) {
        setError(nextError);
        inputRef.current?.focus();
        return;
      }
      onFinish(request, value);
      return;
    }
    if (request.kind === "confirm") onFinish(request, true);
    else if (request.kind === "unsaved") onFinish(request, "save");
    else onFinish(request, null);
  };

  const onKeyDown = (event: React.KeyboardEvent<HTMLDialogElement>) => {
    if (event.key === "Tab") {
      const items = focusable(dialogRef.current);
      if (!items.length) return;
      const first = items[0];
      const last = items[items.length - 1];
      if (event.shiftKey && document.activeElement === first) {
        event.preventDefault();
        last.focus();
      } else if (!event.shiftKey && document.activeElement === last) {
        event.preventDefault();
        first.focus();
      }
    }
  };

  const title = request.options.title;
  const message = request.options.message;
  const danger = request.kind === "confirm" && request.options.danger;
  const confirmLabel =
    request.kind === "unsaved"
      ? request.options.saveLabel ?? "Сохранить"
      : request.options.confirmLabel ?? (request.kind === "confirm" ? "Подтвердить" : "ОК");
  const cancelLabel =
    request.kind === "confirm"
      ? request.options.cancelLabel ?? "Отмена"
      : request.kind === "prompt"
        ? request.options.cancelLabel ?? "Отмена"
        : request.kind === "unsaved"
          ? request.options.cancelLabel ?? "Отмена"
          : null;

  return (
    <dialog
      ref={dialogRef}
      aria-labelledby={titleId}
      aria-describedby={messageId}
      data-app-dialog="true"
      onCancel={(event) => {
        event.preventDefault();
        event.stopPropagation();
        cancel();
      }}
      onMouseDown={(event) => {
        if (event.target === event.currentTarget) cancel();
      }}
      onKeyDown={onKeyDown}
      className="dialog-enter m-auto w-[min(448px,calc(100vw-32px))] overflow-hidden rounded-[var(--radius-dialog)] border border-[var(--border)] bg-[var(--surface)] p-0 text-[var(--text)] shadow-[var(--elevation)] backdrop:bg-black/55 backdrop:backdrop-blur-sm"
    >
      <form
        onSubmit={(event) => {
          event.preventDefault();
          accept();
        }}
      >
        <header className="flex items-center gap-2 border-b border-[var(--border)] px-4 py-3">
          <h2 id={titleId} className="min-w-0 flex-1 truncate text-sm font-semibold">
            {title}
          </h2>
          <button
            type="button"
            aria-label="Закрыть"
            onClick={cancel}
            className="rounded p-1 text-[var(--muted)] hover:bg-[var(--hover)] hover:text-[var(--text)]"
          >
            <X size={16} />
          </button>
        </header>
        <div className="space-y-3 px-4 py-4">
          {message && (
            <p id={messageId} className="whitespace-pre-wrap text-[13px] leading-5 text-[var(--text-secondary)]">
              {message}
            </p>
          )}
          {request.kind === "prompt" && (
            <div className="space-y-2">
              {request.options.label && (
                <label htmlFor={`app-dialog-input-${request.id}`} className="block text-xs text-[var(--muted)]">
                  {request.options.label}
                </label>
              )}
              <div className="flex items-center gap-2">
                {request.options.inputType === "color" && (
                  <input
                    type="color"
                    aria-label="Выбор цвета"
                    value={/^#[0-9a-fA-F]{6}$/.test(value) ? value : "#5271ff"}
                    onChange={(event) => {
                      setValue(event.target.value);
                      setError("");
                    }}
                    className="h-9 w-10 shrink-0 cursor-pointer rounded border border-[var(--border)] bg-[var(--input)] p-1"
                  />
                )}
                <input
                  ref={inputRef}
                  id={`app-dialog-input-${request.id}`}
                  value={value}
                  placeholder={request.options.placeholder}
                  onChange={(event) => {
                    setValue(event.target.value);
                    setError("");
                  }}
                  aria-invalid={!!error}
                  aria-describedby={error ? `app-dialog-error-${request.id}` : undefined}
                  className="h-9 min-w-0 flex-1 rounded-[var(--radius-sm)] border border-[var(--border)] bg-[var(--input)] px-2 text-sm text-[var(--text)] placeholder:text-[var(--muted)]"
                />
              </div>
              {error && (
                <p id={`app-dialog-error-${request.id}`} role="alert" className="text-xs text-[var(--error)]">
                  {error}
                </p>
              )}
            </div>
          )}
        </div>
        <footer className="flex items-center justify-end gap-2 border-t border-[var(--border)] px-4 py-3">
          {cancelLabel && (
            <button
              ref={request.kind === "unsaved" ? cancelRef : undefined}
              type="button"
              onClick={cancel}
              className="rounded-[var(--radius-sm)] border border-[var(--border)] px-3 py-1.5 text-xs text-[var(--text)] hover:bg-[var(--hover)]"
            >
              {cancelLabel}
            </button>
          )}
          {request.kind === "unsaved" && (
            <button
              type="button"
              onClick={() => onFinish(request, "discard")}
              className="rounded-[var(--radius-sm)] border border-[var(--error)]/40 px-3 py-1.5 text-xs text-[var(--error)] hover:bg-[var(--error-bg)]"
            >
              {request.options.discardLabel ?? "Не сохранять"}
            </button>
          )}
          <button
            ref={request.kind === "unsaved" ? undefined : confirmRef}
            type="submit"
            className={`rounded-[var(--radius-sm)] px-3 py-1.5 text-xs font-medium text-[var(--on-accent)] ${
              danger ? "bg-[var(--error)]" : "bg-[var(--accent)] hover:bg-[var(--accent-hover)]"
            }`}
          >
            {confirmLabel}
          </button>
        </footer>
      </form>
    </dialog>
  );
}

export function DialogProvider({ children }: { children: React.ReactNode }) {
  const [active, setActive] = useState<DialogRequest | null>(null);
  const activeRef = useRef<DialogRequest | null>(null);
  const queueRef = useRef<DialogRequest[]>([]);
  const idRef = useRef(1);
  const [toasts, setToasts] = useState<ToastItem[]>([]);
  const timersRef = useRef(new Map<number, number>());

  const dismiss = useCallback((id: number) => {
    const timer = timersRef.current.get(id);
    if (timer) {
      window.clearTimeout(timer);
      timersRef.current.delete(id);
    }
    setToasts((old) => old.filter((toast) => toast.id !== id));
  }, []);

  const notify = useCallback(
    (message: string, tone: DialogTone = "info", options?: ToastOptions) => {
      const id = idRef.current++;
      const persistent = options?.persistent ?? tone === "error";
      setToasts((old) => [...old.slice(-4), { id, message, tone, persistent }]);
      if (!persistent) {
        const duration = options?.duration ?? (tone === "success" ? 2600 : 3600);
        const timer = window.setTimeout(() => {
          timersRef.current.delete(id);
          setToasts((old) => old.filter((toast) => toast.id !== id));
        }, duration);
        timersRef.current.set(id, timer);
      }
      return id;
    },
    [],
  );

  useEffect(() => {
    const timers = timersRef.current;
    return () => {
      for (const timer of timers.values()) window.clearTimeout(timer);
      timers.clear();
    };
  }, []);

  const show = useCallback((request: DialogRequest) => {
    if (activeRef.current) {
      queueRef.current.push(request);
      return;
    }
    activeRef.current = request;
    setActive(request);
  }, []);

  const finish = useCallback((request: DialogRequest, result: string | null | boolean | UnsavedChoice) => {
    if (activeRef.current?.id !== request.id) return;
    activeRef.current = null;
    if (request.kind === "prompt") request.resolve(typeof result === "string" ? result : null);
    else if (request.kind === "confirm") request.resolve(result === true);
    else if (request.kind === "unsaved") request.resolve(result === "save" || result === "discard" ? result : "cancel");
    else request.resolve();
    const next = queueRef.current.shift() ?? null;
    if (next) {
      activeRef.current = next;
      setActive(next);
    } else {
      setActive(null);
    }
  }, []);

  const api = useMemo<DialogsApi>(
    () => ({
      promptText: (options) =>
        new Promise<string | null>((resolve) => {
          show({ id: idRef.current++, kind: "prompt", options, resolve });
        }),
      confirm: (options) =>
        new Promise<boolean>((resolve) => {
          show({ id: idRef.current++, kind: "confirm", options, resolve });
        }),
      confirmUnsaved: (options) =>
        new Promise<UnsavedChoice>((resolve) => {
          show({ id: idRef.current++, kind: "unsaved", options, resolve });
        }),
      alert: (options) =>
        new Promise<void>((resolve) => {
          show({ id: idRef.current++, kind: "alert", options, resolve });
        }),
      notify,
      dismiss,
    }),
    [show, notify, dismiss],
  );

  return (
    <DialogContext.Provider value={api}>
      {children}
      {active && <DialogView key={active.id} request={active} onFinish={finish} />}
      <div
        aria-live="polite"
        aria-atomic="false"
        className="pointer-events-none fixed bottom-4 right-4 z-[220] flex w-[min(360px,calc(100vw-32px))] flex-col gap-2"
      >
        {toasts.map((toast) => {
          const Icon = toneIcon[toast.tone];
          return (
            <div
              key={toast.id}
              role={toast.tone === "error" ? "alert" : "status"}
              className="toast-enter pointer-events-auto flex items-start gap-2 rounded-[var(--radius-md)] border border-[var(--border)] bg-[var(--surface)] px-3 py-2.5 text-xs text-[var(--text)] shadow-[var(--elevation)]"
            >
              <Icon size={16} className={`mt-0.5 shrink-0 ${toneClass[toast.tone]}`} />
              <span className="min-w-0 flex-1 whitespace-pre-wrap break-words leading-5">{toast.message}</span>
              <button
                type="button"
                aria-label="Закрыть уведомление"
                onClick={() => dismiss(toast.id)}
                className="rounded p-0.5 text-[var(--muted)] hover:bg-[var(--hover)] hover:text-[var(--text)]"
              >
                <X size={14} />
              </button>
            </div>
          );
        })}
      </div>
    </DialogContext.Provider>
  );
}
