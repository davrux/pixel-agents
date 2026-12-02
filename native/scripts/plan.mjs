// Reads the work packages from native/docs/ARCHITECTURE.md §11 (the single source of truth),
// checks them, and writes native/docs/PLAN.md plus native/target/plan.json.
//
//   node native/scripts/plan.mjs          check + write
//   node native/scripts/plan.mjs --check  check only (non-zero exit on any problem)
//
// Checks: every feature ID defined in native/docs/spec/*.md is owned by exactly one package,
// no package lists an ID that no spec defines, dependencies name existing packages of a lower
// wave, wave 1 has no dependencies, 12..30 packages, difficulty is hard|routine.
import { readFileSync, writeFileSync, readdirSync, mkdirSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';

const native = join(dirname(fileURLToPath(import.meta.url)), '..');
const arch = readFileSync(join(native, 'docs/ARCHITECTURE.md'), 'utf8');
const checkOnly = process.argv.includes('--check');

// ---- feature IDs defined by the specs -------------------------------------------------------
const ID = /\b(ARCADE|CONFERENCE|EDITORS|HTTP|MATRIX|MUMBLE|RENDER|SCENE|SHAREDLOGIC|SHELL|UI|WIRE)-(\d+)\b/g;
const specDir = join(native, 'docs/spec');
const defined = new Set();
for (const file of readdirSync(specDir).filter((f) => f.endsWith('.md'))) {
  const text = readFileSync(join(specDir, file), 'utf8');
  const prefix = file.replace(/\.md$/, '').toUpperCase();
  // A definition is an ID of the spec's own prefix at the start of a list item or bold marker.
  const def = new RegExp(String.raw`^\s*(?:\|\s*|[-*]\s+)(?:\*\*)?(${prefix}-\d+)\b`, 'gm');
  for (const m of text.matchAll(def)) defined.add(m[1]);
}

// ---- packages from §11 -----------------------------------------------------------------------
const s11 = arch.slice(arch.indexOf('## 11. Work packages'), arch.indexOf('## 12. '));
const heads = [...s11.matchAll(/^### `([a-z0-9-]+)` \(wave (\d+), (hard|routine)\)$/gm)];
const packages = heads.map((h, i) => {
  const body = s11.slice(h.index + h[0].length, i + 1 < heads.length ? heads[i + 1].index : undefined);
  const crateLine = body.match(/^Crate: `native\/crates\/([a-z0-9-]+)`\. Depends on: (.*?)\. Specs: (.*?)\.$/m);
  if (!crateLine) throw new Error(`${h[1]}: no Crate line`);
  const depsText = crateLine[2];
  const dependsOn = /^nothing/.test(depsText) ? [] : [...depsText.matchAll(/`(pa-[a-z0-9-]+)`/g)].map((m) => m[1]);
  const afterCrate = body.slice(body.indexOf(crateLine[0]) + crateLine[0].length);
  const scope = afterCrate.slice(0, afterCrate.indexOf('\nPublic API:')).trim();
  const publicApi = (body.match(/^Public API: (.*)$/m) || [])[1] || '';
  const acc = body.slice(body.indexOf('Acceptance (all headless):'), body.indexOf('\nFeatures ('));
  const acceptance = [...acc.matchAll(/^- (.*)$/gm)].map((m) => m[1]);
  const fm = body.match(/^Features \((\d+)\): (.*)$/m);
  const features = fm && !/^none/.test(fm[2]) ? fm[2].split(',').map((s) => s.trim()) : [];
  if (fm && Number(fm[1]) !== features.length) throw new Error(`${h[1]}: count ${fm[1]} != ${features.length}`);
  return {
    id: h[1], crate: crateLine[1], wave: Number(h[2]), difficulty: h[3], dependsOn,
    specs: crateLine[3].split(',').map((s) => s.trim()), features, scope, publicApi, acceptance,
    needsServer: /isolated (MOCK=8 )?server|test-server\.sh|smoke\.sh/.test(acc),
  };
});

// ---- checks ----------------------------------------------------------------------------------
const problems = [];
const byId = new Map(packages.map((p) => [p.id, p]));
if (packages.length < 12 || packages.length > 30) problems.push(`package count ${packages.length}`);
const owner = new Map();
for (const p of packages) {
  if (p.id !== p.crate) problems.push(`${p.id}: crate dir ${p.crate}`);
  if (p.wave === 1 && p.dependsOn.length) problems.push(`${p.id}: wave 1 with dependencies`);
  for (const d of p.dependsOn) {
    if (!byId.has(d)) problems.push(`${p.id}: unknown dependency ${d}`);
    else if (byId.get(d).wave >= p.wave) problems.push(`${p.id} (wave ${p.wave}) depends on ${d} (wave ${byId.get(d).wave})`);
  }
  for (const f of p.features) {
    if (!/^[A-Z]+-\d+$/.test(f)) problems.push(`${p.id}: malformed ID ${f}`);
    if (owner.has(f)) problems.push(`${f} owned by ${owner.get(f)} and ${p.id}`);
    owner.set(f, p.id);
    if (!defined.has(f)) problems.push(`${p.id}: ${f} is not defined by any spec`);
  }
}
for (const f of defined) if (!owner.has(f)) problems.push(`${f} has no owner`);
const total = packages.reduce((n, p) => n + p.features.length, 0);
console.log(`${packages.length} packages, ${defined.size} spec IDs, ${total} owned, ${problems.length} problems`);
for (const p of problems) console.log('  ' + p);
if (problems.length) process.exit(1);
if (checkOnly) process.exit(0);

// ---- outputs ---------------------------------------------------------------------------------
mkdirSync(join(native, 'target'), { recursive: true });
writeFileSync(join(native, 'target/plan.json'), JSON.stringify(packages, null, 2) + '\n');

const esc = (s) => s.replace(/\|/g, '\\|').replace(/\n+/g, ' ');
const sorted = [...packages].sort((a, b) => a.wave - b.wave || a.id.localeCompare(b.id));
let md = `# Native client: work-package plan

Generated by \`native/scripts/plan.mjs\` from [ARCHITECTURE.md](ARCHITECTURE.md) §11, which is the
source of truth (scope, public API and acceptance in full are there; amendments A1-A12 in §16).
Do not edit this file by hand; edit §11 and re-run the script, which also checks that every one
of the ${defined.size} feature IDs defined in \`native/docs/spec/*.md\` is owned by exactly one package.

${packages.length} packages, ${Math.max(...packages.map((p) => p.wave))} waves, ${defined.size} feature IDs, each owned once.
A package depends only on lower waves. \`hard\` = byte-level decoding, cryptography, real-time
audio, the render core or concurrency; \`routine\` = a clear spec carried out carefully.
Every acceptance check runs without a display; checks that need a window, macOS, Windows, a real
Murmur, a real homeserver or real audio hardware are listed as unverified, not as passed.

## Summary

| wave | package (crate dir) | difficulty | depends on | features | server |
|---:|---|---|---|---:|---|
${sorted.map((p) => `| ${p.wave} | \`${p.id}\` | ${p.difficulty} | ${p.dependsOn.join(', ') || '-'} | ${p.features.length} | ${p.needsServer ? 'yes' : 'no'} |`).join('\n')}

## Packages

| wave | package | difficulty | depends on | specs | scope | acceptance (all headless) | features |
|---:|---|---|---|---|---|---|---|
${sorted.map((p) => `| ${p.wave} | \`${p.id}\` | ${p.difficulty} | ${p.dependsOn.join(', ') || '-'} | ${p.specs.join(', ')} | ${esc(p.scope)} | ${p.acceptance.map((a, i) => `(${i + 1}) ${esc(a)}`).join('<br>')} | ${p.features.join(', ') || 'none (infrastructure)'} |`).join('\n')}

## Headless smoke mode of the final binary

\`pixel-agents-native --smoke --server <origin> --zone <zone> --seconds <n> --png <file> [--size 1400x813]\`
(token in \`PIXEL_SMOKE_TOKEN\`), owned by \`pa-app\`: no window and no surface (headless wgpu device,
offscreen target); joins exactly as the windowed client does; decodes state for \`n\` seconds with the
real scheduler; renders the last frame to the PNG; exits 0 on success, 2 on any decode error or
decode report, 3 on a refused join or failed authentication, 4 on a render failure, 5 if the
loading phase never finished. \`native/scripts/smoke.sh [port]\` starts an isolated MOCK=8 server
(port 27130, data dir \`native/target/test-data/27130\`, admin token \`nativetest12\`), creates an
account through \`/desktop/token\`, runs the binary, compares the PNG with the pa-drawlist
reference, stops the server by the PID it started, and fails on any non-zero exit. CI runs it
on Linux (lavapipe) and on macOS (Metal), against the packaged binary.

## How macOS (and Windows) is verified

- Here (Linux, no rustup, no std for other targets): \`native/scripts/xtarget.sh\` proves the
  macOS and Windows dependency trees **resolve** and contain no Linux-only crate. Nothing is
  compiled for macOS or Windows on this machine.
- macOS CI (\`native/ci/macos.yml\`, drafted; installing it under \`.github/\` is an owner action):
  macos-14 (arm64) and macos-15 build with opus \`bundled\` and the pre-fetched libwebrtc, run all
  tests, the offscreen render oracle on Metal and \`smoke.sh\`, and build the ad-hoc signed
  \`.app\`/\`.dmg\` with \`pixel-webhost\` inside.
- A real Mac runs \`native/docs/MACOS-CHECKLIST.md\` once per release (TCC prompts, hotkey
  permission, tray, notifications, dock badge, Keychain import, IME, ScreenCaptureKit, a cabinet).
- Until both have passed, macOS is reported **unverified**. Windows: \`native/ci/windows.yml\`
  (check + GPU-free tests); until it has run, Windows is "resolves only".
`;
writeFileSync(join(native, 'docs/PLAN.md'), md);

// Regenerate the summary table inside ARCHITECTURE.md §11.
const start = arch.indexOf('| wave | package (crate dir) |');
const end = arch.indexOf('\nTotal: ', start);
const end2 = arch.indexOf('\n', end + 1);
const table = `| wave | package (crate dir) | difficulty | depends on | features | server |
|---:|---|---|---|---:|---|
${sorted.map((p) => `| ${p.wave} | \`${p.id}\` | ${p.difficulty} | ${p.dependsOn.join(', ') || '-'} | ${p.features.length} | ${p.needsServer ? 'yes' : 'no'} |`).join('\n')}
`;
const totalLine = `\nTotal: ${packages.length} packages (${packages.length - 1} in the workspace, \`pa-webhost\` in its own), ${defined.size} feature IDs, each owned exactly once (checked by \`native/scripts/plan.mjs --check\` against every ID the twelve specs define); generated table, see [PLAN.md](PLAN.md).`;
writeFileSync(join(native, 'docs/ARCHITECTURE.md'), arch.slice(0, start) + table + totalLine + arch.slice(end2));
console.log('wrote docs/PLAN.md, target/plan.json, ARCHITECTURE.md §11 table');
