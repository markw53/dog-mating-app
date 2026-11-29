import { defineConfig } from 'vitest/config';

export default defineConfig({
  test: {
    include: ['tests/**/*.test.ts'],
    globalSetup: ['./setup/global.ts'],
    // Files share one server and database. Running them one at a time keeps
    // global counts (admin stats, match pools) predictable.
    fileParallelism: false,
    testTimeout: 20_000,
    hookTimeout: 120_000,
  },
});
