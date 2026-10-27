// Only what Signal's own classes don't cover. Colors come from Signal's Axo tokens, so light,
// dark, and high-contrast themes follow Signal.

export const CSS = `
.Preferences.hm-active .Preferences__scroll-area > button[aria-current="page"]:not([data-harmonic]) { background: transparent; }
.hm-nav-icon { display: inline-flex; width: 18px; height: 18px; align-items: center; justify-content: center; }

.hm-page { position: absolute; inset: 0; z-index: 5; display: flex; flex-direction: column; padding-top: 28px; min-height: 0; }
.hm-header { height: 52px; flex-shrink: 0; display: grid; grid-template-columns: 1fr auto 1fr; align-items: center; gap: 8px; padding: 0 16px; }
.hm-title { grid-column: 2; grid-row: 1; padding: 6px 0; }
.hm-back { grid-column: 1; grid-row: 1; justify-self: start; display: inline-flex; padding: 6px; border: none; border-radius: 9999px;
  background: none; color: var(--axo-color-label-primary); cursor: pointer; }
.hm-back:hover { background: var(--axo-color-fill-secondary); }
.hm-scroll { min-height: 0; flex-grow: 1; overflow-y: auto; overflow-x: hidden; overscroll-behavior: none; scrollbar-gutter: stable both-edges; }
.hm-footnote { margin: 8px 16px 0; color: var(--axo-color-label-secondary); }
.hm-value { display: inline-flex; white-space: nowrap; align-items: center; gap: 4px; color: var(--axo-color-label-secondary); }
.hm-inline { display: inline-flex; align-items: center; gap: 8px; position: relative; z-index: 11; }
.hm-row-button:hover { background: var(--axo-color-fill-secondary); border-radius: 12px; opacity: .5; }

.hm-combo { max-width: 200px; border: none; cursor: pointer; position: relative; z-index: 11; }
/* Signal's menus: the page surface plus a light fill, a hairline border, elevation 2. */
.hm-menu { position: fixed; z-index: 10001; min-width: 160px; max-width: min(360px, calc(100vw - 16px)); max-height: min(360px, calc(100vh - 16px));
  overflow-y: auto; padding: 4px; box-sizing: border-box;
  background: linear-gradient(var(--axo-color-fill-primary), var(--axo-color-fill-primary)), var(--axo-color-surface-primary);
  border: 1px solid var(--axo-color-border-secondary); border-radius: calc(var(--radius-xl, .75rem) * 1.15); corner-shape: superellipse(1.25);
  box-shadow: var(--base-shadow-elevation-2, 0 4px 12px rgba(0,0,0,.2)); color: var(--axo-color-label-primary);
  animation: hm-fade .1s ease-out; }
.hm-menu-item { display: flex; align-items: center; gap: 6px; padding: 6px 12px 6px 6px; border-radius: calc(var(--radius-lg, .5rem) * 1.15);
  corner-shape: superellipse(1.25); cursor: pointer; outline: none; white-space: nowrap; }
.hm-menu-item:hover, .hm-menu-item:focus-visible, .hm-menu-item:focus { background: var(--axo-color-fill-secondary); }
.hm-menu-check { display: inline-flex; width: 16px; flex-shrink: 0; }
.hm-below { grid-column: 1 / -1; padding: 8px 0 4px; }
.hm-inline--wide { display: flex; }
/* Text fields in Signal's newer settings style: the same fill and shape as its dropdown pills. */
.hm-field { margin: 0; min-width: 0; flex: 1; position: relative; z-index: 11; padding: 5px 12px; border: none;
  border-radius: calc(var(--radius-xl, .75rem) * 1.15); corner-shape: superellipse(1.25);
  background: var(--axo-color-fill-primary); color: var(--axo-color-label-primary); }
.hm-field .Input__input { padding: 0; color: inherit; outline: none; background: transparent; font-weight: 500; }
.hm-field .Input__input::placeholder { color: var(--axo-color-label-placeholder); font-weight: 400; }
.hm-field:focus-within { outline: 2px solid var(--axo-color-border-focused-outer, #2c6bed); outline-offset: 1px; }
.hm-field--number { flex: none; width: 76px; border-radius: 9999px; }

.hm-overlay { position: fixed; inset: 0; z-index: 10000; display: grid; place-items: center; background: var(--axo-color-fill-overlay, rgba(0,0,0,.45));
  animation: hm-fade .12s ease-out; }
@keyframes hm-fade { from { opacity: 0; } }
.hm-dialog { width: min(440px, calc(100vw - 32px)); max-height: calc(100vh - 64px); overflow: auto; padding: 20px 24px;
  border-radius: 18px; box-shadow: 0 8px 40px var(--axo-shadow-color-elevation-3, rgba(0,0,0,.35)); }
.hm-dialog h2 { margin: 0 0 8px; }
.hm-dialog-icon { display: inline-flex; margin-bottom: 8px; color: var(--axo-color-label-accent); }
.hm-dialog-body { margin: 0 0 12px; overflow-wrap: anywhere; }
.hm-risks { margin: 0 0 16px; padding-inline-start: 18px; color: var(--axo-color-label-secondary); }
.hm-risks li { margin: 4px 0; }
.hm-dialog-actions { display: flex; justify-content: flex-end; gap: 8px; }

.hm-deco { width: 0; min-width: 100%; }
`;
