// Builds the runtime into dist/harmonic.js (embedded by the host) and each plugin's ui.ts into ui.js.
import { build } from 'esbuild';
import { existsSync, readdirSync } from 'node:fs';
import { join } from 'node:path';

const common = { bundle: true, format: 'iife', target: 'chrome120', charset: 'utf8', legalComments: 'none' };

await build({ ...common, entryPoints: ['src/index.ts'], outfile: 'dist/harmonic.js' });

const plugins = join(import.meta.dirname, '..', 'plugins');
for (const id of readdirSync(plugins)) {
  const entry = join(plugins, id, 'ui.ts');
  if (existsSync(entry)) await build({ ...common, entryPoints: [entry], outfile: join(plugins, id, 'ui.js') });
}
console.log('built');
