// An ESM resolve/load hook: `import ... from 'electron'` resolves to a stub that reads its parts
// from globalThis.__electronStub, so desktop/src/timetracking/service.ts and settings.ts (which
// import electron at module load) run unchanged under Node.
export async function resolve(specifier, context, next) {
  if (specifier === 'electron') return { url: 'pa-shell-electron-stub:1', shortCircuit: true };
  return next(specifier, context);
}
export async function load(url, context, next) {
  if (url === 'pa-shell-electron-stub:1') {
    return {
      format: 'module',
      shortCircuit: true,
      source:
        'const s = globalThis.__electronStub; export const app = s.app; export const safeStorage = s.safeStorage; ' +
        'export const ipcMain = s.ipcMain; export const BrowserWindow = s.BrowserWindow; ' +
        'export default { app, safeStorage, ipcMain, BrowserWindow };',
    };
  }
  return next(url, context);
}
