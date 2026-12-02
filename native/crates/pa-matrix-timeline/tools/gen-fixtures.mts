/**
 * Golden fixtures for pa-matrix-timeline, produced by the unchanged TypeScript client:
 *
 *   tests/fixtures/markdown.json   toHtml over hand-written and seeded-random composer text, with and without mentions
 *   tests/fixtures/mentions.json   mentionQueryAt (every caret), rankCandidates, findMentions, mentionTokenRe, hrefs, permalinks
 *   tests/fixtures/richhtml.json   renderFormattedBody over an Element-style corpus, serialised as a node tree (jsdom)
 *   tests/fixtures/fmt.json        fmtRelative, fmtBytes, describeFile, linkify, dayLabel, messageActionsFor, reactionLabel
 *   tests/fixtures/emoji.json      the picker's search over the curated table, looksLikeEmoji
 *   src/emoji_data.rs              the 422-entry table, verbatim and in order
 *
 * jsdom stands in for the browser's DOMParser (the HTML5 parsing algorithm is the same one). It is found through
 * PA_JSDOM (a directory containing `lib/api.js`), which must be set.
 *
 * Run through native/crates/pa-matrix-timeline/tools/gen-fixtures.sh. No network, nothing is written outside the crate.
 */
import { writeFileSync } from 'node:fs';
import vm from 'node:vm';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';

const HERE = dirname(fileURLToPath(import.meta.url));
const CRATE = join(HERE, '..');
const CLIENT = join(HERE, '../../../../client/src/matrix');
const JSDOM_DIR = process.env.PA_JSDOM;
if (!JSDOM_DIR) {
  throw new Error('set PA_JSDOM to a jsdom package directory (…/node_modules/jsdom)');
}

const { JSDOM } = await import(join(JSDOM_DIR, 'lib/api.js'));
const dom = new JSDOM('<!doctype html><html><body></body></html>');
const g = globalThis as Record<string, unknown>;
for (const k of ['window', 'DOMParser', 'Node', 'HTMLElement', 'HTMLAnchorElement', 'Element', 'DocumentFragment']) {
  g[k] = (dom.window as Record<string, unknown>)[k] ?? dom.window;
}
g.document = dom.window.document;

const md = await import(join(CLIENT, 'markdown.ts'));
const mn = await import(join(CLIENT, 'mentions.ts'));
const rh = await import(join(CLIENT, 'richHtml.ts'));
const tl = await import(join(CLIENT, 'timeline.ts'));
const ed = await import(join(CLIENT, 'emojiData.ts'));

function lcg(seed: number): () => number {
  let s = seed >>> 0;
  return () => {
    s = (Math.imul(s, 1664525) + 1013904223) >>> 0;
    return s / 4294967296;
  };
}
const write = (rel: string, v: unknown): void => {
  console.log('write', rel);
  writeFileSync(join(CRATE, rel), JSON.stringify(v));
};

// ------------------------------------------------------------------ markdown
const rnd = lcg(20261130);
const pick = <T,>(a: readonly T[]): T => a[Math.floor(rnd() * a.length)]!;

const MEMBERS = [
  { userId: '@ann:x.org', name: 'Ann', avatarMxc: null },
  { userId: '@annlee:x.org', name: 'Ann Lee', avatarMxc: null },
  { userId: '@bob_smith:x.org', name: 'Bob_Smith', avatarMxc: null },
  { userId: '@star:x.org', name: '*Star*', avatarMxc: null },
  { userId: '@eve:y.net', name: 'Eve (ops)', avatarMxc: null },
  { userId: '@zoe:x.org', name: '', avatarMxc: null },
  { userId: '@jose:x.org', name: 'José Álvarez', avatarMxc: null },
  { userId: '@kim:x.org', name: '金 太郎', avatarMxc: null },
];

const MD_FIXED: string[] = [
  '', ' ', 'hello', 'hello world', 'a\nb', 'a\n\nb', '\n\nx\n\n', 'a\r\nb', 'a\rb',
  '**bold**', '__bold__', '*it*', '_it_', '~~del~~', '**a** and *b* and ~~c~~',
  'a_b_c', '2 * 3 * 4', 'snake_case_name', '**bold *nested* inside**', '*a **b** c*', '***both***',
  '`code`', '``a ` b``', '`**no**`', 'x `a` y `b` z', '`unclosed', '``', '` `', '```', '```\ncode\n```', '```js\nlet a = 1;\n```',
  '```js\nlet a = "<b>";\n```', '~~~\ntilde\n~~~', '````\n```\ninner\n```\n````', '```\nunterminated', '```c++\nx\n```\n', '  ```\nindented\n  ```',
  '```a b\nx\n```',
  '[t](https://e.org)', '[t](javascript:alert(1))', '[](https://e.org)', '[a](ftp://f.org/x)', '[a](mailto:a@b.c)', '[a](matrix:u/@a:b.c)',
  '[a](data:text/html,x)', '[a](/relative)', '[a](https://e.org/a b)', '[a *b*](https://e.org)', '[x](HTTP://EXAMPLE.org/A)', '[x](https://e.org/ü)',
  '[x](https://[::1]/)', '[x](tel:+4912345)', '[x](xmpp:a@b.c)', '[x](magnet:?xt=urn:btih:1)', '[x](  https://e.org)',
  'see https://example.org/a_b_c.', 'https://e.org/x?a=1&b=2, then', '(https://e.org/x)', 'https://e.org/x!!!', 'http://a.b/c;', 'go to https://e.org/*x*',
  'a https://e.org b https://f.org.', 'https://', 'https://e.org/<b>',
  '# H1', '## H2 **b**', '###### H6', '####### H7', '#nospace', '# ', '#  spaced  ', '   # indented heading', '    # too indented',
  '> quote', '> a\n> b', '>a\n>b\n\nafter', '> **b**\ntext', '  > indented', '>', '> ',
  '- a', '- a\n- b', '* a\n* b', '+ a\n+ b', '- a\n* b', '1. a\n2. b', '5. a\n6. b', '0. zero', '1) a\n2) b', '- a\n1. b', '1. a\n- b',
  '999999999. big', '1234567890. toolong', '-a', '- ', '-', '1.a',
  '---', '***', '___', '- - -', '--', '----------', '  ---', '    ---', '---\ntext', 'text\n---',
  'a\n\n\nb', '\na', 'a\n', 'line1\nline2\n\nline3',
  'para\n- list\ntext', 'para\n> quote', 'para\n# head\npara2', 'para\n```\ncode\n```\nafter',
  'hello \u0000 world **x**', '\u0001\u0002 **x**', 'a\u0000b', '**x** \u0002 y',
  '\u0000 0 \u0000', 'sentinel \u00000\u0000 **b**',
  '<b>raw</b> **x**', '&amp; **x**', '"quoted" \'single\' **x**', 'a < b > c **x**',
  '**', '****', '~~', '~~~~', '* *', '_ _', '__x__', '__ x __', '(__x__)', '(_x_)', '_x_.', '_x_y', '_x_ y', 'a *b', 'a* b',
  '*a*b', '*a*\nb', '*a\nb*', '**a\nb**', '~~a\nb~~',
  'emoji **😀** and `😀`', '日本語 **太字** です', 'مرحبا **x**', '**a**b', 'a**b**', '_a_b_c_',
  '@Ann hello', 'hi @Ann Lee!', 'hi @Ann Lee', '@Bob_Smith said *hi*', '@*Star* x', 'mail bob@Ann.org', '(@Ann)', '"@Ann"', '@Ann,@Ann Lee',
  '@ann:x.org hi', 'hi @annlee:x.org.', '`@Ann` code', '```\n@Ann\n```', '[@Ann](https://e.org)', '@Eve (ops) there', '@José Álvarez hola', '@金 太郎 yo',
  '@zoe:x.org', 'x@zoe:x.org', '@Ann\n@Ann Lee', '- @Ann\n- @Bob_Smith', '> @Ann quoted', '# @Ann', 'a @Ann_ b', '@Ann’s', '“@Ann”', '‘@Ann’',
];

const MENTION_SETS: { userId: string; name: string; token: string }[][] = [
  [],
  [{ userId: '@ann:x.org', name: 'Ann', token: '@Ann' }],
  [
    { userId: '@annlee:x.org', name: 'Ann Lee', token: '@Ann Lee' },
    { userId: '@ann:x.org', name: 'Ann', token: '@Ann' },
  ],
  [
    { userId: '@bob_smith:x.org', name: 'Bob_Smith', token: '@Bob_Smith' },
    { userId: '@star:x.org', name: '*Star*', token: '@*Star*' },
    { userId: '@eve:y.net', name: 'Eve (ops)', token: '@Eve (ops)' },
  ],
  [
    { userId: '@ann:x.org', name: 'Ann', token: 'x@zoe:x.org' },
    { userId: '@zoe:x.org', name: '@zoe:x.org', token: '@zoe:x.org' },
    { userId: '@annlee:x.org', name: 'Ann Lee', token: '@annlee:x.org' },
    { userId: '@jose:x.org', name: 'José Álvarez', token: '@José Álvarez' },
    { userId: '@kim:x.org', name: '金 太郎', token: '@金 太郎' },
  ],
];

const FRAGS = [
  '**', '*', '_', '__', '~~', '`', '``', '```', '\n', '\n', ' ', ' ', 'a', 'b', 'word', 'x_y', '[t](https://e.org)', '[t](nope:x)', '[', ']', '(', ')',
  'https://e.org/p', 'https://e.org/p.', '> ', '- ', '* ', '+ ', '1. ', '2) ', '# ', '## ', '---', '@Ann', '@Ann Lee', '@annlee:x.org', '.', ',', '!', '?', '<', '&', '"', "'", '\r\n', '😀', 'é', '\t',
];

const mdCases: unknown[] = [];
// toHtml never returns for a line that is a block start but matches no block rule (```a b, say): its paragraph
// loop consumes nothing. That is a defect of the TypeScript (native DEV-TL-01); such inputs are recorded as
// `hang: true` and the native converter is only required to terminate on them.
const sandbox = vm.createContext({});
const toHtmlGuarded = (src: string, mentions: unknown): { html: string | null; hang: boolean } => {
  // markdown.ts's URL_RE is a module-level /g regex that hasMarkup() leaves with a stale lastIndex when the URL it
  // found sits where the converter never calls the linkifier (inside a fence); the next message would then be scanned
  // from the middle. A one-word message with a mention runs the linkifier, which resets it, so every case starts clean
  // (the native port evaluates the test statelessly, as the spec says).
  md.toHtml('x', [{ userId: '@a:b', name: 'a', token: '@a' }]);
  Object.assign(sandbox, { toHtml: md.toHtml, src, mentions });
  try {
    return { html: vm.runInContext('toHtml(src, mentions)', sandbox, { timeout: 150 }) as string | null, hang: false };
  } catch {
    return { html: null, hang: true };
  }
};
const addMd = (src: string, mentions: (typeof MENTION_SETS)[number]): void => {
  mdCases.push({ src, mentions, ...toHtmlGuarded(src, mentions) });
};
for (const src of MD_FIXED) {
  addMd(src, []);
  if (src.includes('@')) for (const set of MENTION_SETS) addMd(src, set);
}
for (let i = 0; i < 1600; i++) {
  const n = 1 + Math.floor(rnd() * 9);
  let src = '';
  for (let k = 0; k < n; k++) src += pick(FRAGS);
  addMd(src, src.includes('@') && rnd() < 0.6 ? pick(MENTION_SETS) : []);
}
write('tests/fixtures/markdown.json', mdCases);

// ------------------------------------------------------------------ mentions
const u16 = (s: string): number[] => Array.from({ length: s.length }, (_, i) => i);
const QUERY_TEXTS = [
  '', '@', '@a', 'hi @Ann', 'hi @Ann Lee', 'hi @Ann  Lee', 'bob@example.org', '(@x', '[@x', '{@x', '"@x', "'@x", '“@x', '‘@x', '.@x', 'a\n@b', '@a\nb',
  '@ x', '@  x', 'x @', '@@', 'a @b @c', '@é', '@😀 x', 'a 😀 @b', '@' + 'x'.repeat(70), 'y '.repeat(40) + '@z', ' '.repeat(3) + '@k', '@Ann Lee and more words here',
  'hi\t@t', 'hi @n', '@a b c d',
];
const queryCases: unknown[] = [];
for (const text of QUERY_TEXTS) {
  for (const caret of u16(text).concat([text.length])) {
    // A caret between the halves of a surrogate pair has no character index (and its slice is not valid JSON).
    if (caret > 0 && caret < text.length && /[\ud800-\udbff]/.test(text[caret - 1]!) && /[\udc00-\udfff]/.test(text[caret]!)) continue;
    queryCases.push({ text, caret, out: mn.mentionQueryAt(text, caret) });
  }
}
const RANK_QUERIES = ['', ' ', 'a', 'A', 'ann', 'Ann ', 'ann l', 'lee', 'smith', 'bob', 'bob_', 'x.org', ':x', 'jose', 'josé', 'alvarez', 'álv', '金', '太', 'ops', '(o', '*', 'star', 'zoe', 'z', 'e', 'é', 'ÅNN', 'ａｎｎ', 'x'];
const rankCases: unknown[] = [];
const RECENTS = [[], ['@kim:x.org', '@eve:y.net', '@kim:x.org'], ['@zoe:x.org', '@ann:x.org', '@jose:x.org', '@bob_smith:x.org']];
for (const q of RANK_QUERIES) {
  for (const recent of RECENTS) {
    for (const limit of [8, 3]) {
      rankCases.push({ query: q, recent, limit, out: mn.rankCandidates(MEMBERS, q, recent, limit).map((m: { userId: string }) => m.userId) });
    }
  }
}
// A larger roster, to exercise the limit and the ordering ties.
const BIG = Array.from({ length: 30 }, (_, i) => ({ userId: `@user${i}:x.org`, name: i % 3 === 0 ? `Anna ${i}` : i % 3 === 1 ? `anton-${i}` : `Bea ${i}`, avatarMxc: null }));
for (const q of ['', 'a', 'an', 'anna', 'bea 1', '1', 'user2']) {
  rankCases.push({ query: q, recent: ['@user5:x.org', '@user3:x.org'], limit: 8, roster: 'big', out: mn.rankCandidates(BIG, q, ['@user5:x.org', '@user3:x.org'], 8).map((m: { userId: string }) => m.userId) });
}
const BODIES = [
  'no at sign', '@Ann', 'hi @Ann!', '@Ann Lee and @Ann', '@Ann Lee, @Ann; @annlee:x.org', '`@Ann`', '`@Ann` @Ann', '```\n@Ann\n```\n@Ann Lee', '~~~\n@Ann\n~~~ x\n@Ann',
  '````\n```\n@Ann\n```\n@Ann\n````', 'bob@Ann.org', '(@Ann)', '"@Ann"', '@Ann’s', '@Bob_Smith', '@*Star*', '@Eve (ops)', '@zoe:x.org', '@jose:x.org @José Álvarez', '@金 太郎、', '@金 太郎 x',
  '@@Ann', 'a@Ann', '@Ann@Ann', '@Ann\n@Ann', '@annlee:x.org @annlee:x.org', '@Ann Lee’', 'x @Ann.y', '@Ann...', '@Ann]', '@Ann}',
];
const findCases: unknown[] = [];
for (const body of BODIES) findCases.push({ body, out: mn.findMentions(body, MEMBERS) });
const tokenCases: unknown[] = [];
for (const tokens of [[], ['@Ann'], ['@Ann', '@Ann Lee'], ['@a.b', 'x+y', '(z)', '[q]', '\\'], ['@Ann', '@Ann'], ['@Ann Lee', '@Ann', '@Ann L']]) {
  const re = mn.mentionTokenRe(tokens);
  for (const text of ['@Ann', '@Ann Lee', ' @Ann.', 'x@Ann', '(@Ann)', '@a.b!', 'x+y', '(z) [q] \\', '@Ann L', '@Ann Lee@Ann']) {
    tokenCases.push({ tokens, text, matches: re ? Array.from(text.matchAll(re)).map((m) => [m.index, m[0]]) : null });
  }
}
const hrefCases = ['@a:b.c', '@a:b.c/x', '@ä:b'].map((id) => ({ id, out: mn.mentionHref(id) }));
const PERMA = [
  'https://matrix.to/#/@ann:x.org', 'https://matrix.to/#/%40ann%3Ax.org', 'https://matrix.to/#/@ann:x.org?via=x', 'https://matrix.to/#/!room:x.org', 'https://matrix.to/#/#alias:x.org',
  'https://matrix.to/#/$event', 'https://matrix.to/#@ann:x.org', 'https://matrix.to/@ann:x.org', 'http://matrix.to/#/@ann:x.org', 'https://example.org/#/@ann:x.org', 'not a url',
  'https://matrix.to/#/@a b:x.org', 'https://matrix.to/#/@ann', 'https://matrix.to/#/@:x', 'https://matrix.to/#/@a/b:x.org', 'https://MATRIX.TO/#/@ann:x.org', 'https://matrix.to/#/%E0%A4%A',
  'https://matrix.to/#/@ann:x.org/$ev', 'https://matrix.to/#/@a:b:c', 'matrix:u/ann:x.org', '', 'https://matrix.to/#/@ann:x.org#frag', 'https://user@matrix.to/#/@ann:x.org',
];
const permaCases = PERMA.map((href) => ({ href, out: mn.userIdFromPermalink(href) }));
const textCases = MEMBERS.map((m) => ({ userId: m.userId, name: m.name, out: mn.mentionText(m) }));
write('tests/fixtures/mentions.json', { members: MEMBERS, big: BIG, query: queryCases, rank: rankCases, find: findCases, tokens: tokenCases, href: hrefCases, permalink: permaCases, text: textCases });

// ------------------------------------------------------------------ richHtml
interface TNode { t: 'text'; v: string }
interface ENode { t: 'el'; tag: string; attrs: Record<string, string>; kids: SNode[] }
type SNode = TNode | ENode;

function linkifyNodes(text: string): DocumentFragment {
  // timeline.ts keeps this private; the body is copied verbatim (it is a pure function of its argument).
  const frag = document.createDocumentFragment();
  const re = /(https?:\/\/[^\s<]+)/g;
  let last = 0;
  let m: RegExpExecArray | null;
  while ((m = re.exec(text)) !== null) {
    if (m.index > last) frag.appendChild(document.createTextNode(text.slice(last, m.index)));
    let url = m[0];
    const trail = url.match(/[.,!?;:]+$/);
    const tail = trail ? trail[0] : '';
    if (tail) url = url.slice(0, -tail.length);
    const a = document.createElement('a');
    a.className = 'mx-link';
    a.href = url;
    a.target = '_blank';
    a.rel = 'noopener noreferrer nofollow';
    a.textContent = url;
    frag.appendChild(a);
    if (tail) frag.appendChild(document.createTextNode(tail));
    last = m.index + m[0].length;
  }
  if (last < text.length) frag.appendChild(document.createTextNode(text.slice(last)));
  return frag;
}

function ser(node: Node, out: SNode[]): void {
  for (const c of Array.from(node.childNodes)) {
    if (c.nodeType === 3) {
      const v = c.nodeValue ?? '';
      const last = out[out.length - 1];
      if (last && last.t === 'text') last.v += v;
      else out.push({ t: 'text', v });
      continue;
    }
    const el = c as Element;
    const attrs: Record<string, string> = {};
    const tag = el.tagName.toLowerCase();
    if (tag === 'a') attrs.href = el.getAttribute('href') ?? '';
    if (tag === 'code' && el.className) attrs.class = el.className;
    if (tag === 'ol' && el.hasAttribute('start')) attrs.start = el.getAttribute('start')!;
    if (tag === 'span' && el.className) attrs.class = el.className;
    const kids: SNode[] = [];
    ser(el, kids);
    out.push({ t: 'el', tag, attrs, kids });
  }
}

const HTML_FIXED: string[] = [
  '', 'plain text', '<p>hello</p>', '<p>a</p><p>b</p>', 'a<br>b<br/>c', '<b>b</b><strong>s</strong><i>i</i><em>e</em><u>u</u><s>s</s><del>d</del><sup>p</sup><sub>b</sub>',
  '<strike>old</strike>', '<code>c</code>', '<pre><code class="language-rust">fn main() {}\n</code></pre>', '<pre><code class="language-c++">x</code></pre>', '<pre><code class=" language-js ">x</code></pre>',
  '<code class="language-">x</code>', '<code class="language-' + 'a'.repeat(33) + '">x</code>', '<code class="evil language-js">x</code>', '<code class="language-a b">x</code>', '<code class="Language-js">x</code>',
  '<blockquote>q</blockquote>', '<ul><li>a</li><li>b</li></ul>', '<ol start="5"><li>x</li></ol>', '<ol start="5abc"><li>x</li></ol>', '<ol start=" 7"><li>x</li></ol>', '<ol start="0"><li>x</li></ol>',
  '<ol start="-3"><li>x</li></ol>', '<ol start="999999"><li>x</li></ol>', '<ol start="1000000"><li>x</li></ol>', '<ol start="abc"><li>x</li></ol>', '<ol start="1e3"><li>x</li></ol>', '<ol start="12.7"><li>x</li></ol>',
  '<hr>', '<h1>h1</h1><h2>h2</h2><h3>h3</h3><h4>h4</h4><h5>h5</h5><h6>h6</h6>',
  '<table><thead><tr><th>h</th></tr></thead><tbody><tr><td>c</td></tr></tbody><caption>cap</caption></table>', '<details><summary>s</summary>body</details>',
  '<a href="https://e.org">l</a>', '<a href="  https://e.org/x ">l</a>', '<a href="javascript:alert(1)">bad</a>', '<a href="data:text/html,x">bad</a>', '<a href="/rel">rel</a>', '<a href="">e</a>', '<a>none</a>',
  '<a href="mailto:a@b.c">m</a>', '<a href="matrix:r/x:y.z">m</a>', '<a href="https://matrix.to/#/@ann:x.org">Ann</a>', '<a href="https://matrix.to/#/!r:x.org">room</a>', '<a href="ftp://f.org">f</a>',
  '<a href="magnet:?xt=1">m</a>', '<a href="tel:+1">t</a>', '<a href="xmpp:a@b.c">x</a>', '<a href="HTTPS://E.ORG/A">up</a>', '<a href="https://e.org/ü">u</a>', '<a href="https://e.org" onclick="x()" target="_self" class="c">a</a>',
  '<a href="vbscript:x">v</a>', '<a href="  JaVaScRiPt:x">j</a>', '<a href="https://[::1]/">v6</a>', '<a href="http://exa mple.org">sp</a>',
  '<img src="x" alt="smile">', '<img src="x" title="t">', '<img src="x">', '<img alt="">', 'a<img alt="b">c', '<a href="https://e.org"><img alt="in link"></a>',
  '<script>alert(1)</script>', 'a<script>x</script>b', '<style>p{}</style>t', '<noscript>n</noscript>t', '<template>t</template>x', '<iframe src="x">f</iframe>t', '<object>o</object>t', '<embed src=x>t',
  '<svg><text>s</text></svg>t', '<math><mi>m</mi></math>t', '<mx-reply><blockquote>quoted</blockquote></mx-reply>reply text', '<form><input></form>t', '<button>b</button>t', '<select><option>o</option></select>t',
  '<textarea>x</textarea>t', '<link rel=x>t', '<meta charset=x>t', '<base href=x>t', '<title>ti</title>t', '<head><title>x</title></head>t',
  '<font color="#ff0000">red</font>', '<span data-mx-color="#ff0000">c</span>', '<span data-mx-bg-color="#00ff00" style="x">bg</span>', '<span data-mx-spoiler>secret</span>', '<span data-mx-spoiler="why">secret</span>',
  '<span data-mx-maths="x^2"><code>x^2</code></span>', '<div data-mx-maths="y">fallback</div>', '<article>art</article>', '<section><p>sec</p></section>', '<custom-el>ce</custom-el>', '<center>c</center>',
  '<p onclick="x" style="color:red" class="c" id="i">attrs</p>', '<b class="x" style="y">b</b>', '<span style="x">s</span>', '<div><span>nested</span></div>',
  'see https://e.org/x.', '<p>see https://e.org/x, ok</p>', '<code>https://e.org/x</code>', '<pre>https://e.org/x</pre>', '<b>https://e.org/a</b>b', 'https://e.org/a<b>x</b>', 'a https://e.org/p?q=1&amp;r=2 b',
  'http://x.y/z!? tail', 'x https://', 'https://a.b/c;\n', '<pre>line1\nline2</pre>', '<pre>\nleading newline</pre>', '<p>a</p>\n<p>b</p>', 'a &amp; b &lt; c &gt; d &quot; &#39; &nbsp;x', '&unknown; &#x1F600; &#128512;',
  '<p>unclosed', '<b><i>mis</b>nested</i>', '</p>stray', '<<a>>', '< b>', '<!-- comment -->visible', '<![CDATA[x]]>', '<?php echo 1 ?>t', '<!DOCTYPE html><p>d</p>', '<html><body><p>full</p></body></html>',
  '<body onload=x>b</body>', '<html lang=x>t</html>', '<table><tr><td>implied</td></tr></table>', '<p><p>two', '<ul><li>a<li>b</ul>', '<br><br><br>', '\n\n', '   ', '<p> </p>', '<p></p>', '<b></b>',
  '<ruby>漢<rt>kan</rt></ruby>', '<p>日本語 <b>太字</b></p>', '<p dir="rtl">مرحبا</p>', '<span>😀</span>', '\u0000x', 'a\u0000b', '<a href="https://e.org">x</a><a href="javascript:x">y</a>',
  '<noscript><p>n</p></noscript>', '<p>before<noscript>x</noscript>after</p>', '<select><b>x</b></select>', '<table><b>foster</b><tr><td>x</td></tr></table>',
  '<pre><code>a</code><code>b</code></pre>', '<code><b>bold in code</b></code>', '<pre><b>b in pre</b> https://e.org/q</pre>', '<code>a <a href="https://e.org">l</a></code>',
  '<details><summary>https://e.org/x</summary></details>', '<mx-reply><blockquote><a href="https://matrix.to/#/!r:x.org/$e">In reply to</a> <a href="https://matrix.to/#/@a:b.c">@a:b.c</a><br>old</blockquote></mx-reply>new',
];
function nest(tag: string, depth: number, inner: string): string {
  return `<${tag}>`.repeat(depth) + inner + `</${tag}>`.repeat(depth);
}
HTML_FIXED.push(
  nest('div', 31, 'x'), nest('div', 32, 'x'), nest('div', 33, 'x'), nest('b', 40, 'deep'), nest('font', 40, 'unknown beyond depth'), nest('font', 33, nest('b', 2, 'mixed')),
  nest('div', 31, '<b>at32</b><font><b>x</b></font>'), nest('span', 30, '<a href="https://e.org">link</a>'), nest('span', 32, '<a href="https://e.org">link</a>'), nest('span', 33, '<a href="https://e.org">link</a>'),
  nest('pre', 33, 'p'), nest('blockquote', 20, nest('ul', 14, '<li>x</li>')),
  '<b>x</b>'.repeat(3999), '<b>x</b>'.repeat(2000), 'x '.repeat(3990) + '<b>y</b>'.repeat(30), '<p>' + 'a'.repeat(5000) + '</p>',
  Array.from({ length: 4001 }, (_, i) => `<i>${i}</i>`).join(''), Array.from({ length: 1500 }, () => '<br>').join('') + 'tail', '<ul>' + '<li>i</li>'.repeat(1990) + '</ul>', '<ul>' + '<li>i</li>'.repeat(2000) + '</ul>',
  '<img alt="a">'.repeat(4001), 'text '.repeat(500) + '<script>x</script>'.repeat(10),
);
// Seeded tag soup.
const TAGS = ['p', 'b', 'i', 'a href="https://e.org"', 'a href="javascript:x"', 'code', 'pre', 'ul', 'li', 'ol start="3"', 'font color=red', 'span', 'div', 'blockquote', 'table', 'tr', 'td', 'script', 'img alt="im"', 'mx-reply', 'br', 'hr', 'h2', 'del', 'sup', 'details', 'summary', 'svg', 'x-y'];
const TEXTS = ['t', 'word', ' ', 'https://e.org/p.', '&amp;', '<', 'é', '😀', '\n'];
const rnd2 = lcg(777);
const p2 = <T,>(a: readonly T[]): T => a[Math.floor(rnd2() * a.length)]!;
for (let i = 0; i < 800; i++) {
  const n = 2 + Math.floor(rnd2() * 12);
  let s = '';
  const open: string[] = [];
  for (let k = 0; k < n; k++) {
    const r = rnd2();
    if (r < 0.4) {
      const t = p2(TAGS);
      s += `<${t}>`;
      open.push(t.split(' ')[0]!);
    } else if (r < 0.6 && open.length) {
      s += `</${open.pop()}>`;
    } else {
      s += p2(TEXTS);
    }
  }
  HTML_FIXED.push(s);
}
const richCases = HTML_FIXED.map((html) => {
  const r = rh.renderFormattedBody(html, linkifyNodes);
  if (!r) return { html, out: null };
  const nodes: SNode[] = [];
  ser(r.fragment, nodes);
  return { html, out: { nodes, truncated: r.truncated } };
});
const hasCases = [
  { format: 'org.matrix.custom.html', formatted_body: 'x' }, { format: 'org.matrix.custom.html', formatted_body: '' }, { format: 'org.matrix.custom.html' }, { format: 'other', formatted_body: 'x' },
  { formatted_body: 'x' }, { format: 'org.matrix.custom.html', formatted_body: 5 }, {}, { format: 'ORG.MATRIX.CUSTOM.HTML', formatted_body: 'x' },
].map((content) => ({ content, out: rh.hasFormattedBody(content) }));
write('tests/fixtures/richhtml.json', { cases: richCases, has: hasCases });

// ------------------------------------------------------------------ fmt
process.env.TZ = 'UTC';
const utcOffsets: unknown[] = [];
const NOW = Date.UTC(2026, 10, 30, 12, 0, 0); // Mon 2026-11-30 12:00 UTC
const relDiffs = [-5000, 0, 1, 59_999, 60_000, 60_001, 3_599_999, 3_600_000, 86_399_999, 86_400_000, 86_400_001, 3 * 86_400_000, 6 * 86_400_000 + 86_399_999, 7 * 86_400_000 - 1, 7 * 86_400_000, 7 * 86_400_000 + 1, 40 * 86_400_000, 400 * 86_400_000];
const TZS: { name: string; offsetMinutes: number }[] = [
  { name: 'UTC', offsetMinutes: 0 },
  { name: 'Asia/Kolkata', offsetMinutes: 330 },
  { name: 'Pacific/Honolulu', offsetMinutes: -600 },
];
const relCases: unknown[] = [];
const dayCases: unknown[] = [];
const dayLabel = (ts: number, now: number): string => {
  // Verbatim from timeline.ts:121-128 (module-private there).
  const MONTHS = ['Jan', 'Feb', 'Mar', 'Apr', 'May', 'Jun', 'Jul', 'Aug', 'Sep', 'Oct', 'Nov', 'Dec'];
  const same = (a: Date, b: Date): boolean => a.getFullYear() === b.getFullYear() && a.getMonth() === b.getMonth() && a.getDate() === b.getDate();
  const d = new Date(ts);
  const n = new Date(now);
  if (same(d, n)) return 'Today';
  const yest = new Date(now - 86_400_000);
  if (same(d, yest)) return 'Yesterday';
  return `${d.getDate()} ${MONTHS[d.getMonth()]}`;
};
for (const tz of TZS) {
  process.env.TZ = tz.name;
  for (const now of [NOW, Date.UTC(2026, 0, 1, 0, 0, 0), Date.UTC(2026, 11, 31, 23, 59, 59), Date.UTC(2026, 2, 1, 0, 30, 0)]) {
    for (const d of relDiffs) relCases.push({ tz: tz.offsetMinutes, ts: now - d, now, out: tl.fmtRelative(now - d, now) });
    for (let h = -60; h <= 12; h += 3) {
      const ts = now + h * 3_600_000 + (h % 2) * 1_800_000;
      dayCases.push({ tz: tz.offsetMinutes, ts, now, out: dayLabel(ts, now) });
    }
  }
}
process.env.TZ = 'UTC';
void utcOffsets;
const bytesCases = [NaN, Infinity, -Infinity, -1, 0, 0.4, 1, 999, 999.4, 999.5, 1000, 1049, 1050, 1500, 9949, 9950, 9999, 10_000, 10_049, 12_345, 99_999, 100_000, 999_499, 999_500, 999_999, 1_000_000, 1_049_999, 1_050_000,
  9_999_999, 10_000_000, 999_499_999, 999_500_000, 999_999_999, 1_000_000_000, 123_456_789_012, 999_500_000_000, 999_999_999_999_999, 1e15, 1e18].map((n) => ({ n: Number.isFinite(n) ? n : null, kind: Number.isNaN(n) ? 'nan' : n === Infinity ? 'inf' : n === -Infinity ? '-inf' : 'n', out: tl.fmtBytes(n) }));
const MIMES = ['', 'image/png', 'application/pdf', 'application/octet-stream', 'text/plain', 'video/mp4', 'video/webm', 'video/ogg', 'video/quicktime', 'audio/mpeg', 'x', 'a/b/c', 'application/vnd.ms-excel',
  'application/x-' + 'q'.repeat(24), 'application/x-' + 'q'.repeat(25), 'text/plain; charset=utf-8', 'text/Plain', 'a/b+xml', 'a/b.c-d_e', 'a/'];
const describeCases: unknown[] = [];
for (const mimetype of MIMES) {
  for (const size of [0, 5, 1234, 12_345_678]) {
    for (const msgtype of ['m.file', 'm.video', 'm.audio']) {
      const content = { msgtype, body: 'f', mimetype, size, info: { mimetype, size } };
      describeCases.push({ msgtype, mimetype, size, playable: mimetype === 'video/mp4' || mimetype === 'video/webm' || mimetype === 'video/ogg', out: tl.describeFile(content) });
    }
  }
}
const LINKIFY = ['', 'plain', 'https://e.org', 'a https://e.org b', 'see https://e.org/x.', 'https://e.org/x?a=1&b=2!', 'https://e.org/x...', '(https://e.org/x)', 'http://a http://b', 'https://', 'x<y https://e.org/<b>',
  'HTTPS://E.ORG', 'ftp://nope', 'javascript:alert(1)', '"https://e.org/q"', "it's https://e.org/'x'", 'https://e.org/a b', 'https://e.org/a\nb', 'a&b https://e.org/&', 'https://e.org/:', 'https://e.org/;,', '😀 https://e.org/😀.', 'x https://e.org/日本語。'];
const linkifyCases = LINKIFY.map((text) => ({ text, out: tl.linkify(text) }));
const actionCases: unknown[] = [];
const bools = [true, false];
for (const hasId of bools) for (const echo of [undefined, 'pending', 'failed']) for (const redacted of bools) for (const decrypting of bools) for (const decryptErr of bools) for (const inThread of [true, false, undefined]) {
  for (const msgtype of ['m.text', 'm.image', 'm.file', 'm.emote', undefined]) for (const body of ['x', '  ']) for (const canEdit of [true, false]) {
    for (const url of [true, false]) {
      const ev = {
        event_id: hasId ? '$e' : '', echo, redacted, decrypting, decryptError: decryptErr ? { code: 'c', text: 't' } : undefined, inThread,
        canEdit, canRedact: !canEdit, content: { msgtype, body, ...(url ? { url: 'mxc://s/i' } : {}) },
      };
      actionCases.push({ hasId, echo: echo ?? null, redacted, decrypting, decryptErr, inThread: inThread ?? null, msgtype: msgtype ?? null, body, canEdit, url, out: tl.messageActionsFor(ev) });
    }
  }
}
const reactionLabel = (key: string): string => {
  const points = Array.from(key);
  return points.length > 8 ? `${points.slice(0, 8).join('')}…` : key;
};
const reactionCases = ['👍', '❤️', '', '12345678', '123456789', '😀😀😀😀😀😀😀😀😀', '👨‍👩‍👧‍👦', 'é'.repeat(9), 'a'.repeat(50)].map((key) => ({ key, out: reactionLabel(key) }));
write('tests/fixtures/fmt.json', { relative: relCases, day: dayCases, bytes: bytesCases, describe: describeCases, linkify: linkifyCases, actions: actionCases, reaction: reactionCases });

// ------------------------------------------------------------------ emoji
const cats = ed.EMOJI_CATEGORIES as { label: string; entries: [string, string][] }[];
const looksLikeEmoji = (q: string): boolean => q.length > 0 && Array.from(q).length <= 8 && !/[a-z0-9]/i.test(q);
const searchOf = (raw: string): { hits: [string, string][]; none: string | null } => {
  // emojiPicker.ts renderList, verbatim in logic.
  const q = raw.trim().toLowerCase();
  if (q === '') return { hits: [], none: null };
  const hits = cats.flatMap((cat) => cat.entries.filter(([emoji, name]) => name.includes(q) || emoji === raw.trim()));
  if (hits.length) return { hits, none: null };
  return { hits: [], none: looksLikeEmoji(raw.trim()) ? `Press Enter to use “${raw.trim()}”` : 'No matches — paste any emoji instead' };
};
const SEARCHES = ['', ' ', 'smile', 'SMILE', '  Smile ', 'heart', 'face', 'a', 'e', 'zzzz', '😀', ' 😀 ', '👍', '🇩🇪', 'x y', 'flag', 'red', 'cat dog', 'dog', '👨‍👩‍👧', '❤️', '❤', '!!!', '123456789', '日本', '🙂🙂🙂🙂🙂🙂🙂🙂🙂', '🙂🙂🙂🙂🙂🙂🙂🙂', 'AB', '#', '*'];
const searchCases = SEARCHES.map((raw) => ({ raw, ...searchOf(raw), looks: looksLikeEmoji(raw.trim()) }));
const looksCases = ['', 'a', 'A9', '😀', '😀😀😀😀😀😀😀😀', '😀😀😀😀😀😀😀😀😀', '!?', '→', '1', 'é', 'ß'].map((q) => ({ q, out: looksLikeEmoji(q) }));
write('tests/fixtures/emoji.json', { counts: cats.map((c) => [c.label, c.entries.length]), search: searchCases, looks: looksCases, table: cats });

// The table itself, as Rust source (rustfmt runs over it from the wrapper).
const rs = (s: string): string => JSON.stringify(s).replace(/\\u([0-9a-fA-F]{4})/g, (_m, h: string) => `\\u{${h}}`);
let src = '//! The picker\'s curated set, generated by `tools/gen-fixtures.mts` from `client/src/matrix/emojiData.ts`: 422\n';
src += '//! entries in nine categories, verbatim and in order (the order is visible in the grid and in search results).\n\n';
src += '/// One category: its heading and `(emoji, keywords)` entries.\npub struct Category {\n    /// Section heading.\n    pub label: &\'static str,\n    /// `(emoji, keywords)`.\n    pub entries: &\'static [(&\'static str, &\'static str)],\n}\n\n';
src += '/// The nine categories.\npub static CATEGORIES: &[Category] = &[\n';
for (const c of cats) {
  src += `Category { label: ${rs(c.label)}, entries: &[\n`;
  for (const [e, k] of c.entries) src += `(${rs(e)}, ${rs(k)}),\n`;
  src += ']},\n';
}
src += '];\n';
writeFileSync(join(CRATE, 'src/emoji_data.rs'), src);
console.log(`markdown ${mdCases.length}, rank ${rankCases.length}, query ${queryCases.length}, richhtml ${richCases.length}, emoji ${cats.reduce((n, c) => n + c.entries.length, 0)}`);
