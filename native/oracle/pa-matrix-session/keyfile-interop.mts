/**
 * The TypeScript client's key-file codec (client/src/matrix/keyfile.ts, byte-compatible with
 * Element) as a command line, for the interoperability test of pa-matrix-session
 * (tests/keyfile_interop.rs). Reads and writes only the paths it is given.
 *
 *   decrypt <file> <passphrase>                    prints the plaintext JSON
 *   encrypt <plaintext-file> <passphrase> <rounds> prints the key file
 *
 * Run from server/ (it has tsx):  node --import tsx native/oracle/pa-matrix-session/keyfile-interop.mts ...
 */
import { readFileSync } from 'node:fs';
import { join } from 'node:path';
import { pathToFileURL } from 'node:url';

const REPO = join(import.meta.dirname, '..', '..', '..');
const kf: any = await import(pathToFileURL(join(REPO, 'client/src/matrix/keyfile.ts')).href);

const [mode, file, passphrase, rounds] = process.argv.slice(2);
if (mode === 'decrypt') {
  process.stdout.write(await kf.decryptKeyFile(readFileSync(file, 'utf8'), passphrase));
} else if (mode === 'encrypt') {
  process.stdout.write(await kf.encryptKeyFile(readFileSync(file, 'utf8'), passphrase, Number(rounds)));
} else {
  process.stderr.write('usage: decrypt <file> <passphrase> | encrypt <plain> <passphrase> <rounds>\n');
  process.exit(2);
}
