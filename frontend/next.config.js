// The browser talks only to this address, so the session cookie needs no CORS.
// Next.js fixes this value when it builds, not when it starts.
const server = process.env.RAG_SERVER_URL || "http://localhost:8080";

/** @type {import('next').NextConfig} */
const nextConfig = {
  reactStrictMode: true,
  output: "standalone",
  // Compression would hold back streamed answers.
  compress: false,
  // The default of 10 MB cuts off larger uploads. The server itself allows 50 MB.
  experimental: { proxyClientMaxBodySize: "51mb" },
  async rewrites() {
    return [{ source: "/api/:path*", destination: `${server}/api/:path*` }];
  },
};

module.exports = nextConfig;
