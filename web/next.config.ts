import type { NextConfig } from "next";

const isDev = process.env.NODE_ENV === "development";
// During `pnpm dev` the Rust API runs separately; proxy /api to it.
const apiTarget = process.env.MDBPANEL_API ?? "http://127.0.0.1:18443";

const nextConfig: NextConfig = {
  // Production build is a static export embedded into the Rust binary.
  output: isDev ? undefined : "export",
  images: { unoptimized: true },
  devIndicators: false,
  allowedDevOrigins: ["127.0.0.1", "localhost"],
  turbopack: {
    rules: {
      "*.css": {
        loaders: ["@tailwindcss/turbopack"],
        as: "*.css",
      },
    },
  },
  ...(isDev && {
    async rewrites() {
      return [
        { source: "/api/:path*", destination: `${apiTarget}/api/:path*` },
        { source: "/pma", destination: `${apiTarget}/pma` },
        { source: "/pma/:path*", destination: `${apiTarget}/pma/:path*` },
      ];
    },
  }),
};

export default nextConfig;
