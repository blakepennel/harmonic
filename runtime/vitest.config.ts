import { defineConfig } from 'vitest/config';

export default defineConfig({
  test: {
    environment: 'jsdom',
    include: ['test/**/*.test.ts'],
    setupFiles: ['test/setup.ts'],
    restoreMocks: true,
    coverage: {
      provider: 'v8',
      include: ['src/**/*.ts'],
      // styles.ts is a CSS string; types.ts has no runtime code.
      exclude: ['src/styles.ts', 'src/types.ts'],
      reporter: ['text', 'text-summary'],
    },
  },
});
