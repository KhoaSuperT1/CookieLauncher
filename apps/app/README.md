## CookieLauncher Desktop App

Desktop shell built with [Tauri](https://tauri.app/) and [Vue](https://vuejs.org/), customized from the upstream Modrinth App.

See the root [README.md](../../README.md) and [CHANGELOG.md](../../CHANGELOG.md) for setup, release builds, and differences from upstream.

## Development

### Pre-requisites

Before you begin, ensure you have the following installed on your machine:

- [Node.js](https://nodejs.org/en/)
- [pnpm](https://pnpm.io/)
- [Rust](https://www.rust-lang.org/tools/install)
- [Tauri](https://v2.tauri.app/start/prerequisites/)

### Setup

Follow these steps to set up your development environment:

```bash
pnpm install
pnpm app:dev
```

You should now have a development build of the app running with hot-reloading enabled. Any changes you make to the code will automatically refresh the app.
