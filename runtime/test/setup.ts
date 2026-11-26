import { afterEach } from 'vitest';

// A runtime left running keeps its MutationObserver, which would fire after jsdom shuts down.
afterEach(() => (window as any).__harmonic?._teardown());
