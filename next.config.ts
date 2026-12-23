import type { NextConfig } from "next";
import path from "node:path";

const nextConfig: NextConfig = {
  output: 'export',
  images: { unoptimized: true },
  // Keep Turbopack root inside this repository (avoids parent lockfile discovery).
  turbopack: { root: path.resolve(process.cwd()) },
};

export default nextConfig;
