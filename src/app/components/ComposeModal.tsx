"use client";

import { useEffect, useRef, useState } from "react";
import { X, Save } from "lucide-react";

export interface Draft {
  to: string;
  cc: string;
  bcc: string;
  subject: string;
  body: string;
}

interface ComposeModalProps {
  open: boolean;
  initialDraft: Draft;
  onClose: () => void;
  onSave: (draft: Draft) => void;
}

export default function ComposeModal({
  open,
  initialDraft,
  onClose,
  onSave,
}: ComposeModalProps) {
  const [draft, setDraft] = useState(initialDraft);
  const [showCc, setShowCc] = useState(false);
  const [showBcc, setShowBcc] = useState(false);
  const dialogRef = useRef<HTMLDialogElement>(null);

  useEffect(() => {
    const dialog = dialogRef.current;

    if (open && dialog && !dialog.open) {
      setDraft(initialDraft);
      setShowCc(Boolean(initialDraft.cc));
      setShowBcc(Boolean(initialDraft.bcc));
      dialog.showModal();
    }

    if (!open && dialog?.open) {
      dialog.close();
    }
  }, [open, initialDraft]);

  function update(key: keyof Draft, value: string) {
    setDraft((previous) => ({
      ...previous,
      [key]: value,
    }));
  }

  const fieldClass =
    "min-w-0 flex-1 bg-transparent py-3 text-sm text-zinc-200 placeholder:text-zinc-600";

  return (
    <dialog
      ref={dialogRef}
      onCancel={(event) => {
        event.preventDefault();
        onClose();
      }}
      className="fixed bottom-6 left-auto right-6 top-auto m-0 w-[640px] max-w-[calc(100vw-48px)] rounded-xl border border-[#343640] bg-[#1b1c23] p-0 text-zinc-100 shadow-2xl backdrop:bg-black/40"
    >
      <header className="flex h-14 items-center justify-between border-b border-[#343640] px-5">
        <span className="font-semibold">Новое письмо</span>

        <button
          onClick={onClose}
          className="rounded p-2 text-zinc-400 hover:bg-white/5"
        >
          <X size={18} />
        </button>
      </header>

      <div className="px-5">
        <div className="flex items-center gap-3 border-b border-[#2b2d36]">
          <label htmlFor="compose-to" className="w-12 text-xs text-zinc-500">
            Кому
          </label>

          <input
            id="compose-to"
            value={draft.to}
            onChange={(e) => update("to", e.target.value)}
            placeholder="mail@example.com"
            className={fieldClass}
          />

          <button
            onClick={() => setShowCc(!showCc)}
            className="text-xs text-zinc-500 hover:text-white"
          >
            Cc
          </button>

          <button
            onClick={() => setShowBcc(!showBcc)}
            className="text-xs text-zinc-500 hover:text-white"
          >
            Bcc
          </button>
        </div>

        {showCc && (
          <div className="flex items-center gap-3 border-b border-[#2b2d36]">
            <label htmlFor="compose-cc" className="w-12 text-xs text-zinc-500">
              Копия
            </label>

            <input
              id="compose-cc"
              value={draft.cc}
              onChange={(e) => update("cc", e.target.value)}
              className={fieldClass}
            />
          </div>
        )}

        {showBcc && (
          <div className="flex items-center gap-3 border-b border-[#2b2d36]">
            <label htmlFor="compose-bcc" className="w-12 text-xs text-zinc-500">
              Bcc
            </label>

            <input
              id="compose-bcc"
              value={draft.bcc}
              onChange={(e) => update("bcc", e.target.value)}
              className={fieldClass}
            />
          </div>
        )}

        <div className="flex items-center gap-3 border-b border-[#2b2d36]">
          <label htmlFor="compose-subject" className="w-12 text-xs text-zinc-500">
            Тема
          </label>

          <input
            id="compose-subject"
            value={draft.subject}
            onChange={(e) => update("subject", e.target.value)}
            className={fieldClass}
          />
        </div>

        <textarea
          aria-label="Текст письма"
          value={draft.body}
          onChange={(e) => update("body", e.target.value)}
          placeholder="Напишите сообщение..."
          className="h-72 max-h-[45vh] w-full resize-none bg-transparent py-5 text-sm leading-6 text-zinc-200 placeholder:text-zinc-600"
        />
      </div>

      <footer className="flex items-center justify-between border-t border-[#343640] p-4">
        <button
          onClick={() => onSave(draft)}
          className="flex items-center gap-2 rounded-lg bg-[#5271ff] px-4 py-2.5 text-sm font-medium text-white hover:bg-[#6480ff]"
        >
          <Save size={16} />
          Сохранить черновик
        </button>

        <span className="text-xs text-zinc-500">
          Локальный черновик
        </span>
      </footer>
    </dialog>
  );
}