# macOS: what no runner can check

ARCHITECTURE.md section 10. A CI job (`native/ci/macos.yml`) proves that the client builds, links,
renders on Metal and starts against a server. It cannot prove anything that needs a person, a
permission dialog or a piece of hardware. Until **the workflow has run green AND this list has been
walked through once on a real Mac**, every result that mentions macOS says **unverified**.

Run it on both an Apple-silicon Mac and, if one is at hand, an Intel one. Build the `.dmg` with
`native/scripts/package-macos.sh`, drag the app to `/Applications`, and start it from there (not from a
terminal: a terminal inherits permissions the Finder launch does not).

Tick each line, with the macOS version and the machine, and put the sheet in the PR that installs the
workflow.

## Launch and identity

- [ ] The app starts at all (an unsigned arm64 binary does not; the ad-hoc signature is what lets it).
      Gatekeeper's first-launch dialog is the expected one for an ad-hoc signature: right-click, Open.
- [ ] The Dock and the menu bar say **Pixel Agents Native**; the window title is
      `pixel-agents · MetroCity`; the icon is the repository's.
- [ ] `~/Library/Application Support/pixel-agents-native/` is created, and `pixel-agents/` (Electron's)
      is untouched, whether or not the Electron app is installed.
- [ ] A second launch brings the first to the front instead of opening another window.
- [ ] Closing the window leaves the app running (macOS keeps it alive with no window, DEV-SHELL-1);
      clicking the Dock icon opens a window again (`activate`).
- [ ] Cmd-Q quits; a downloaded update is **not** offered (the updater says macOS refuses updates
      without a real signature).

## Permissions (TCC)

- [ ] First use of the microphone (Mumble push-to-talk or a call) shows the system prompt with the text
      "Pixel Agents uses the microphone for voice chat and calls." Deny, then allow in System Settings
      and confirm the client recovers without a restart.
- [ ] First use of the camera in a call shows "Pixel Agents uses the camera when you turn it on in a
      call." A call without the camera never asks.
- [ ] Screen sharing (ScreenCaptureKit): the picker appears, a window and a display can be shared, and
      the "Screen Recording" permission prompt is the OS's. Stopping the share releases the indicator.
- [ ] Global push-to-talk hotkeys need **Accessibility** permission: the client asks once, says what it
      needs when it is missing, and the rest of the app works without it.

## Chrome

- [ ] Tray (menu-bar) icon: unread variant, tooltip, the menu items of shell.md 3.3, **Check for
      updates…** says "Self-update is not available here." with the macOS reason.
- [ ] Dock badge shows the Matrix unread count and clears at zero.
- [ ] Notifications appear for a Matrix message while the window is in the background, are silent when
      asked to be, and **clicking one brings the window forward**.
- [ ] The Retina display: the world is crisp at 2x (it is drawn at CSS size and blitted NEAREST), the
      egui chrome is sharp, a window dragged between a Retina and a non-Retina display re-lays itself out.
- [ ] IME: type with **Kotoeri (Japanese)** and **Pinyin (Chinese)** in the chat line and in a Matrix
      composer: the preedit shows, candidates appear beside the caret, commit lands. (Known: bidi while
      editing is a recorded deviation, DEV-09.)
- [ ] Text: Hebrew and Arabic in a chat line render right-to-left; an emoji renders in colour.

## Secrets and import

- [ ] Sign in; quit; start again: the session is still there (the token came back from the **Keychain**,
      service `org.pixelagents.native`). "Keychain unavailable" is never shown on a normal login keychain.
- [ ] With the Electron app installed and signed in: the one-time import offers the server and the
      trusted certificates; the Electron **secrets** import only if their decryption succeeds (the
      Keychain asks for permission to read Electron's "Safe Storage" entry), and a refusal degrades to
      "sign in again" without an error.

## Web content and calls

- [ ] An arcade cabinet opens in the **WKWebView helper** window (`pixel-webhost`, inside the `.app`): js-dos
      starts, keyboard input reaches it, saves round-trip through the server, closing the cabinet ends the
      helper process (Activity Monitor shows no stray `pixel-webhost`).
- [ ] An iframe action opens its page in the helper; a non-https page opens the system browser instead.
- [ ] A LiveKit call joins, audio flows both ways with echo cancellation, a camera tile renders.
- [ ] A Mumble session against a real Murmur: join, talk, mute, deafen, channel change reaches the server
      (`voiceChannel`), push-to-talk with the global hotkey.

## Resource budget (windowed, which no headless run measures)

With a real window at the display's native resolution, in a zone with six typing agents and two pets:

- [ ] Activity Monitor: the app is at most about 5 % of one core while things animate and about 0 %
      while nothing does.
- [ ] Hidden behind another window or minimised: about 0 %.
- [ ] Memory with the world alone (no Matrix, no call, no Mumble): under 150 MB.

Record the numbers; they replace "unmeasured" in OPEN.md.
