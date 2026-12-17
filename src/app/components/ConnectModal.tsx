"use client";

import { useState, useEffect, useRef } from "react";
import type { FormEvent } from "react";
import { invoke } from "@tauri-apps/api/core";

import {
  Mail,
  X,
  LockKeyhole,
  Server,
  UserRound,
  Eye,
  EyeOff,
  LoaderCircle,
  AlertCircle,
} from "lucide-react";

export interface ImapConfig {
  host: string;
  port: number;
  login: string;
  password: string;
}

interface ConnectModalProps {
  open: boolean;
  connected: boolean;
  initialConfig: ImapConfig;
  onClose: () => void;
  onConnected: (config: ImapConfig, remember: boolean) => void | Promise<void>;
  remember?: boolean;
}

const inputClass =
  "h-11 w-full rounded-[var(--radius-md)] border border-[var(--border)] bg-[var(--input)] px-3 text-sm text-[var(--text)] placeholder:text-[var(--muted)] focus:border-[var(--focus-ring)] focus:outline-none";

export default function ConnectModal({
  open,
  connected,
  initialConfig,
  onClose,
  onConnected,
  remember = false,
}: ConnectModalProps) {
  const [config, setConfig] = useState(initialConfig);
  const [loading, setLoading] = useState(false);
  const [showPassword, setShowPassword] = useState(false);
  const [rememberPassword, setRememberPassword] = useState(false);
  const [error, setError] = useState("");

  const dialogRef = useRef<HTMLDialogElement>(null);

  useEffect(() => {
    const dialog = dialogRef.current;

    if (!open) {
      if (dialog?.open) {
        dialog.close();
      }
      return;
    }

    setConfig(initialConfig);
    setError("");
    setShowPassword(false);

    setRememberPassword(remember);

    if (dialog && !dialog.open) {
      dialog.showModal();
    }
  }, [open, initialConfig, remember]);

  function update<K extends keyof ImapConfig>(
    key: K,
    value: ImapConfig[K]
  ) {
    setConfig((previous) => ({
      ...previous,
      [key]: value,
    }));

    setError("");
  }

  async function handleConnect(event: FormEvent) {
    event.preventDefault();

    if (loading) return;

    setError("");

    if (
      !config.host.trim() ||
      !config.login.trim() ||
      !config.password
    ) {
      setError("Заполните все поля подключения.");
      return;
    }

    if (
      !Number.isInteger(config.port) ||
      config.port < 1 ||
      config.port > 65535
    ) {
      setError("Укажите корректный порт.");
      return;
    }

    setLoading(true);

    const normalizedConfig: ImapConfig = {
      host: config.host.trim(),
      port: config.port,
      login: config.login.trim(),
      password: config.password,
    };

    try {
      const result = await invoke<unknown>(
        "test_imap_connection",
        {
          host: normalizedConfig.host,
          port: normalizedConfig.port,
          login: normalizedConfig.login,
          password: normalizedConfig.password,
        }
      );

      if (
        result === false ||
        (
          typeof result === "object" &&
          result !== null &&
          "success" in result &&
          result.success === false
        )
      ) {
        throw new Error(
          "IMAP-сервер отклонил подключение."
        );
      }

      // Сохраняем настройки только после успешной проверки.


      // Открываем основной интерфейс.
      await onConnected(normalizedConfig, rememberPassword);

      // Удаляем пароль из состояния формы.
      setConfig({
        ...normalizedConfig,
        password: "",
      });
    } catch (err) {
      setError(
        err instanceof Error
          ? err.message
          : typeof err === "string"
            ? err
            : "Не удалось подключиться к IMAP-серверу."
      );
    } finally {
      setLoading(false);
    }
  }

  return (
    <dialog
      ref={dialogRef}
      onCancel={(event) => {
        event.preventDefault();

        if (connected && !loading) {
          onClose();
        }
      }}
      className="m-auto w-[440px] max-w-[calc(100vw-32px)] rounded-[var(--radius-dialog)] border border-[var(--border)] bg-[var(--surface)] p-0 text-[var(--text)] shadow-[var(--elevation-lg)] backdrop:bg-black/65"
    >
      <div className="p-7">
        <div className="flex items-start justify-between">
          <div className="flex h-12 w-12 items-center justify-center rounded-xl bg-[var(--accent-soft)] text-[var(--accent)]">
            <Mail size={24} />
          </div>

          {connected && (
            <button
              type="button"
              disabled={loading}
              onClick={onClose}
              aria-label="Закрыть настройки"
              className="rounded-lg p-2 text-[var(--muted)] hover:bg-[var(--hover)] hover:text-[var(--text)]"
            >
              <X size={19} />
            </button>
          )}
        </div>

        <h2 className="mt-5 text-xl font-semibold tracking-tight">
          Подключение почты
        </h2>

        <p className="mt-2 text-sm leading-6 text-[var(--muted)]">
          Подключите почтовый ящик через IMAP.
        </p>

        <form
          onSubmit={handleConnect}
          className="mt-6 space-y-4"
        >
          {/* IMAP-сервер и порт */}
          <div className="grid grid-cols-[1fr_90px] gap-3">
            <div>
              <label
                htmlFor="imap-host"
                className="mb-2 flex items-center gap-2 text-xs font-medium text-[var(--text-secondary)]"
              >
                <Server size={13} />
                IMAP-сервер
              </label>

              <input
                id="imap-host"
                required
                disabled={loading}
                value={config.host}
                onChange={(e) =>
                  update("host", e.target.value)
                }
                placeholder="imap.example.com"
                className={inputClass}
              />
            </div>

            <div>
              <label
                htmlFor="imap-port"
                className="mb-2 block text-xs font-medium text-[var(--text-secondary)]"
              >
                Порт
              </label>

              <input
                id="imap-port"
                type="number"
                min={1}
                max={65535}
                required
                disabled={loading}
                value={config.port || ""}
                onChange={(e) =>
                  update("port", Number(e.target.value))
                }
                className={inputClass}
              />
            </div>
          </div>

          {/* Логин */}
          <div>
            <label
              htmlFor="imap-login"
              className="mb-2 flex items-center gap-2 text-xs font-medium text-[var(--text-secondary)]"
            >
              <UserRound size={13} />
              Логин
            </label>

            <input
              id="imap-login"
              required
              disabled={loading}
              autoComplete="username"
              value={config.login}
              onChange={(e) =>
                update("login", e.target.value)
              }
              placeholder="mail@example.com"
              className={inputClass}
            />
          </div>

          {/* Пароль */}
          <div>
            <label
              htmlFor="imap-password"
              className="mb-2 flex items-center gap-2 text-xs font-medium text-[var(--text-secondary)]"
            >
              <LockKeyhole size={13} />
              Пароль
            </label>

            <div className="relative">
              <input
                id="imap-password"
                required
                disabled={loading}
                type={showPassword ? "text" : "password"}
                autoComplete="current-password"
                value={config.password}
                onChange={(e) =>
                  update("password", e.target.value)
                }
                placeholder="••••••••••••"
                className={`${inputClass} pr-11`}
              />

              <button
                type="button"
                aria-label="Показать или скрыть пароль"
                onClick={() =>
                  setShowPassword(!showPassword)
                }
                className="absolute right-3 top-1/2 -translate-y-1/2 text-[var(--muted)] hover:text-[var(--text)]"
              >
                {showPassword ? (
                  <EyeOff size={17} />
                ) : (
                  <Eye size={17} />
                )}
              </button>
            </div>
          </div>

          {/* Запомнить пароль */}
          <label className="flex cursor-pointer items-center gap-3 rounded-lg border border-[var(--border)] bg-[var(--input)] px-3 py-3 transition-colors hover:border-[var(--accent)]">
            <input
              type="checkbox"
              checked={rememberPassword}
              disabled={loading}
              onChange={(e) =>
                setRememberPassword(e.target.checked)
              }
              className="h-4 w-4 cursor-pointer accent-[var(--accent)]"
            />

            <div className="flex flex-col gap-1">
              <span className="text-sm text-[var(--text)]">
                Запомнить пароль
              </span>

              <span className="text-[11px] text-[var(--muted)]">
                Сохранить пароль на этом устройстве
              </span>
            </div>
          </label>

          {/* Ошибка подключения */}
          {error && (
            <div
              role="alert"
              className="flex items-start gap-2 rounded-lg border border-[var(--error)]/30 bg-[var(--error-bg)] p-3 text-xs leading-5 text-[var(--error)]"
            >
              <AlertCircle
                size={16}
                className="shrink-0"
              />

              <span>{error}</span>
            </div>
          )}

          {/* Подключение */}
          <button
            type="submit"
            disabled={loading}
            className="flex h-11 w-full items-center justify-center gap-2 rounded-lg bg-[var(--accent)] font-medium text-[var(--on-accent)] transition-colors hover:bg-[var(--accent-hover)] disabled:opacity-50"
          >
            {loading ? (
              <>
                <LoaderCircle
                  size={17}
                  className="animate-spin"
                />

                Проверка подключения...
              </>
            ) : (
              "Подключить почту"
            )}
          </button>

          <div className="flex items-center justify-center gap-2 pt-1 text-[11px] text-[var(--muted)]">
            <LockKeyhole size={12} />

            {rememberPassword
              ? "Пароль будет сохранён в связке ключей macOS"
              : "Пароль не будет сохранён"}
          </div>
        </form>
      </div>
    </dialog>
  );
}