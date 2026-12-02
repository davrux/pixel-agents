/**
 * Run a function that exists only as a private, un-exported helper inside a repo module that cannot be
 * imported under Node (it pulls in Phaser or the DOM) -- by slicing the function's own source text out of
 * the file and executing exactly that text. Nothing is re-implemented: the bytes that run are the bytes
 * in the TypeScript original, with the type annotations stripped by esbuild.
 */
import { readFileSync } from 'node:fs';

import { requireVia } from './env.mts';

const esbuild = requireVia('tsx', 'esbuild');

/** The source text of `function name(...) {...}` (optionally `export`ed), brace-matched. */
export function sliceFunction(file: string, name: string, text?: string): string {
  const src = text ?? readFileSync(file, 'utf8');
  const re = new RegExp(`(?:export\\s+)?function\\s+${name}\\b`);
  const m = re.exec(src);
  if (!m) throw new Error(`function ${name} not found in ${file}`);
  // First '{' after the parameter list's closing ')': skip over the signature, then match braces.
  let i = src.indexOf('(', m.index);
  let depth = 0;
  for (; i < src.length; i++) {
    const c = src[i];
    if (c === '(') depth++;
    else if (c === ')') {
      depth--;
      if (depth === 0) {
        i++;
        break;
      }
    }
  }
  // The body is the first '{' that does not belong to the return TYPE (`): { w: number } {`):
  // a type brace follows ':', '|', '&', '<' or ','; the body brace follows an identifier, ')' or '}'.
  const matchClose = (from: number): number => {
    let d = 0;
    for (let k = from; k < src.length; k++) {
      if (src[k] === '{') d++;
      else if (src[k] === '}') {
        d--;
        if (d === 0) return k;
      }
    }
    throw new Error(`unbalanced braces in ${name}`);
  };
  let open = i;
  for (;;) {
    open = src.indexOf('{', open);
    let p = open - 1;
    while (p > 0 && /\s/.test(src[p])) p--;
    if (':|&<,('.includes(src[p])) open = matchClose(open) + 1;
    else break;
  }
  const j = matchClose(open);
  return src.slice(m.index, j + 1);
}

/** Compile the sliced function to JS and return it as a callable. `scope` supplies free identifiers. */
export function extractFn<T extends (...a: any[]) => any>(file: string, name: string, scope: Record<string, unknown> = {}): { fn: T; source: string } {
  const source = sliceFunction(file, name);
  const js = esbuild.transformSync(source.replace(/^export\s+/, ''), { loader: 'ts', target: 'es2022' }).code as string;
  const keys = Object.keys(scope);
  const fn = new Function(...keys, `${js}\nreturn ${name};`)(...keys.map((k) => scope[k]));
  return { fn: fn as T, source };
}

/** The value of a top-level `const NAME[: type] = <expr>;` in a repo module, evaluated with `scope` in reach. */
export function extractConst(file: string, name: string, scope: Record<string, unknown> = {}): unknown {
  const src = readFileSync(file, 'utf8');
  const m = new RegExp(`(?:export\\s+)?const\\s+${name}\\b[^=]*=\\s*`).exec(src);
  if (!m) throw new Error(`const ${name} not found in ${file}`);
  // Up to the statement's closing ';' that sits at bracket depth 0.
  let d = 0;
  let k = m.index + m[0].length;
  const start = k;
  for (; k < src.length; k++) {
    const c = src[k];
    if ('([{'.includes(c)) d++;
    else if (')]}'.includes(c)) d--;
    else if (c === ';' && d === 0) break;
  }
  const js = esbuild.transformSync(`const __v = ${src.slice(start, k)};`, { loader: 'ts', target: 'es2022' }).code as string;
  const keys = Object.keys(scope);
  return new Function(...keys, `${js}\nreturn __v;`)(...keys.map((k2) => scope[k2]));
}

/**
 * A class METHOD of a repo file, turned into a standalone function that is called with an explicit `this`
 * (the fake object only has to carry the fields the method reads). Same promise as extractFn: the text that
 * runs is the original's text, with types stripped and the modifiers dropped.
 */
export function extractMethod<T extends (...a: any[]) => any>(file: string, name: string, scope: Record<string, unknown> = {}): { fn: T; source: string } {
  const src = readFileSync(file, 'utf8');
  const re = new RegExp(`\\n  (?:(?:private|public|protected|static|async)\\s+)*${name}\\s*\\(`);
  const m = re.exec(src);
  if (!m) throw new Error(`method ${name} not found in ${file}`);
  const start = m.index + 1;
  const header = src.slice(start, m.index + m[0].length);
  const rewritten = `function ${header.trim().replace(/^(?:(?:private|public|protected|static|async)\s+)*/, '')}${src.slice(m.index + m[0].length)}`;
  const fnText = sliceFunction(`data:${name}`, name, rewritten);
  const js = esbuild.transformSync(fnText, { loader: 'ts', target: 'es2022' }).code as string;
  const keys = Object.keys(scope);
  return { fn: new Function(...keys, `${js}\nreturn ${name};`)(...keys.map((k) => scope[k])) as T, source: src.slice(start, start + fnText.length + 20) };
}
