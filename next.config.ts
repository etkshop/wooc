import type { NextConfig } from "next";

const nextConfig = {
  output: 'export',        // ← Включает статический экспорт
  images: { unoptimized: true }, // ← Чтобы картинки работали в статике
};

export default nextConfig;
