# Frontend

Next.js client for the research assistant. A Rust (Leptos) app may replace it; see the [roadmap](../ROADMAP.md).

Needs Node.js 20.9 or newer, and the Rust server running with `RAG_PUBLIC_URL=http://localhost:3000`.

```bash
npm ci
npm run dev      # http://localhost:3000
npm run lint
npm run build
```

`next.config.js` forwards `/api` to the server at `http://localhost:8080`. To use another address, set `RAG_SERVER_URL` when you run `npm run dev` or `npm run build`; it cannot be changed after the build.

Contributor notes are in [`AGENTS.md`](./AGENTS.md).
