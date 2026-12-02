/**
 * What a shot file under `shots/` is written with (see `electron.mts`, which runs them).
 *
 * A shot brings ONE surface of the original client up and says which element to photograph. Add
 * shots for a surface in a file of its own, `shots/<surface>.mts`, exporting `shots: Shot[]`; every
 * file in that directory is loaded, so two people adding surfaces never edit the same file.
 */
export type Page = any;

/** What the stub of the Electron bridge (`window.pixelDesktop`) answers for this shot. */
export interface BridgeCfg {
  /** `getServerUrl()`; `null` is "no server chosen yet" (the connection screen). */
  origin: string | null;
  /** `getToken()`; `null` is "not signed in". */
  bearer: string | null;
  /** `off`: Mumble is not configured. `connected`: a server with four channels and four people. */
  mumble: 'off' | 'connected';
}

export interface Shot {
  name: string;
  /** Overrides of the bridge stub for this shot. */
  bridge?: Partial<BridgeCfg>;
  /** Shorthand for `bridge: { mumble }`. */
  mumble?: 'off' | 'connected';
  /** JavaScript source run in the page before any of its scripts (after the bridge stub): the
   *  place to stub `fetch`, seed `localStorage`, or fake a service the surface talks to. */
  initScript?: string;
  /** `false` skips the sign-in and the wait for the menu bar (a boot or sign-in screen). */
  signIn?: boolean;
  /** Brings the surface up; returns the selector to photograph (`null` = the whole window). */
  run(page: Page): Promise<string | null>;
}

export const click = async (page: Page, selector: string): Promise<void> => {
  await page.locator(selector).first().click();
  await page.waitForTimeout(250);
};
/** A button of the top bar, by its label. */
export const barButton = (label: string): string => `#pa-menubar .pa-btn:has-text("${label}")`;
/** The open popover (a `.pa-panel` that is not a docked window). */
export const POPOVER = '.pa-panel:not(.pa-window):visible';
