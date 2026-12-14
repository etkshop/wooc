"use client";

import { useState } from "react";
import { invoke } from "@tauri-apps/api/core";

export default function Home() {
  const [host, setHost] = useState("mail.example.com");
  const [port, setPort] = useState("993");
  const [login, setLogin] = useState("");
  const [password, setPassword] = useState("");
  const [status, setStatus] = useState<{ type: "success" | "error" | "loading" | null; message: string }>({ type: null, message: "" });

  const handleTestConnection = async () => {
    setStatus({ type: "loading", message: "Подключение..." });
    try {
      // Вызываем нашу Rust-команду
      const response = await invoke<string>("test_imap_connection", {
        host,
        port: parseInt(port, 10),
        login,
        password,
      });
      setStatus({ type: "success", message: response });
    } catch (error) {
      setStatus({ type: "error", message: error as string });
    }
  };

  return (
    <main className="min-h-screen bg-gray-900 text-white flex items-center justify-center p-8">
      <div className="bg-gray-800 p-8 rounded-xl shadow-2xl w-full max-w-md">
        <h1 className="text-2xl font-bold mb-6 text-center">Настройка IMAP</h1>
        
        <div className="space-y-4">
          <div>
            <label className="block text-sm font-medium mb-1">IMAP Сервер (хост)</label>
            <input
              type="text"
              value={host}
              onChange={(e) => setHost(e.target.value)}
              className="w-full bg-gray-700 rounded-lg p-3 text-white focus:outline-none focus:ring-2 focus:ring-blue-500"
            />
          </div>

          <div>
            <label className="block text-sm font-medium mb-1">Порт</label>
            <input
              type="number"
              value={port}
              onChange={(e) => setPort(e.target.value)}
              className="w-full bg-gray-700 rounded-lg p-3 text-white focus:outline-none focus:ring-2 focus:ring-blue-500"
            />
          </div>

          <div>
            <label className="block text-sm font-medium mb-1">Логин (Email)</label>
            <input
              type="text"
              value={login}
              onChange={(e) => setLogin(e.target.value)}
              className="w-full bg-gray-700 rounded-lg p-3 text-white focus:outline-none focus:ring-2 focus:ring-blue-500"
            />
          </div>

          <div>
            <label className="block text-sm font-medium mb-1">Пароль</label>
            <input
              type="password"
              value={password}
              onChange={(e) => setPassword(e.target.value)}
              className="w-full bg-gray-700 rounded-lg p-3 text-white focus:outline-none focus:ring-2 focus:ring-blue-500"
            />
          </div>

          <button
            onClick={handleTestConnection}
            disabled={status.type === "loading"}
            className="w-full bg-blue-600 hover:bg-blue-500 disabled:bg-blue-800 text-white font-bold py-3 px-4 rounded-lg transition-colors mt-4"
          >
            {status.type === "loading" ? "Проверка..." : "Проверить подключение"}
          </button>

          {status.type && (
            <div
              className={`mt-4 p-3 rounded-lg text-sm ${
                status.type === "success"
                  ? "bg-green-900/50 text-green-300 border border-green-700"
                  : status.type === "error"
                  ? "bg-red-900/50 text-red-300 border border-red-700"
                  : "bg-gray-700 text-gray-300"
              }`}
            >
              {status.message}
            </div>
          )}
        </div>
      </div>
    </main>
  );
}