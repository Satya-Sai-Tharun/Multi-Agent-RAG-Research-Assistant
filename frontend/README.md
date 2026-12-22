# Frontend

Next.js client for the research assistant. It will be replaced by a Rust (Leptos) app; see the [implementation plan](../AI_IMPLEMENTATION_PLAN.md).

Needs Node.js 20.9 or newer and the [backend](../README.md#run-it) running.

```bash
npm ci
npm run dev      # http://localhost:3000
npm run lint
npm run build
```

The API address defaults to `http://localhost:8000/api`. To change it, set `NEXT_PUBLIC_API_URL` in `.env.local` before starting or building.

Contributor notes are in [`AGENTS.md`](./AGENTS.md).
