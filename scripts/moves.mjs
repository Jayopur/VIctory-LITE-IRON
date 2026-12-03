// The replay of a movement recording (crates/victory-gpu/src/moves.rs):
//   node scripts/moves.mjs <file> [run log with VICTORY_CARD_METER_PIPELINES=1]
// Says the most a predictor could save ("perfect future"), and how far the
// simple guesses get. Order inside a frame is not known and not used.
import fs from 'node:fs';

const [file, log] = process.argv.slice(2);
const names = new Map();
try {
  for (const l of fs.readFileSync(file.replace(/\.[^.]*$/, '') + '.names', 'utf8').split('\n')) {
    const [id, n] = l.split('\t');
    if (n && /^[0-9a-f]{1,16}$/.test(id)) names.set(BigInt('0x' + id), n.trim());
  }
} catch {}

const K = { Frame: 1, Read: 2, CpuWrite: 3, CardWrite: 4, Told: 5, Copied: 6, Mirror: 7, Wait: 8, Job: 9, Signature: 10, In: 11, Out: 12, Dirty: 13, Possible: 14 };
const frames = new Map();
const frame = f => {
  let x = frames.get(f);
  if (!x) frames.set(f, x = { at: 0, sets: [], told: 0, copied: 0, mirror: 0, wait: 0, jobs: [], dirty: new Set() });
  return x;
};
const fd = fs.openSync(file, 'r');
const buf = Buffer.alloc(16 << 20);
let job = null, total = 0, n;
while ((n = fs.readSync(fd, buf, 0, buf.length, null)) > 0) {
  for (let i = 0; i + 16 <= n; i += 16) {
    const arg = buf.readUInt32LE(i), hi = buf.readUInt32LE(i + 4);
    const kind = hi >>> 24, f = frame(hi & 0xffffff);
    const lo = buf.readUInt32LE(i + 8), top = buf.readUInt32LE(i + 12);
    const value = top * 2 ** 32 + lo;
    total++;
    switch (kind) {
      case K.Frame: f.at = value; break;
      case K.Read: case K.CpuWrite: case K.CardWrite: case K.Possible: (f.sets[kind] ??= new Set()).add(value); break;
      case K.Told: f.told += arg * 1024; break;
      case K.Copied: f.copied += arg; break;
      case K.Mirror: f.mirror += arg; break;
      case K.Wait: f.wait += value; break;
      case K.Dirty: f.dirty.add(value); break;
      case K.Job: job = { id: buf.readBigUInt64LE(i + 8), flags: arg, sig: 0n, ins: [], outs: [] }; f.jobs.push(job); break;
      case K.Signature: job.sig = buf.readBigUInt64LE(i + 8); break;
      case K.In: case K.Out: {
        const list = kind === K.In ? job.ins : job.outs;
        if (top >>> 31) list.push({ page: (top & 0x7fffffff) * 2 ** 32 + lo, count: arg });
        else list.push({ texture: value });
      }
    }
  }
}
// The first and last frames are only partly there.
const order = [...frames.keys()].sort((a, b) => a - b).slice(2, -2).map(k => frames.get(k));
const N = order.length;
if (N < 10) { console.log(`only ${N} frames`); process.exit(1); }
const mean = f => order.reduce((s, x) => s + f(x), 0) / N;
const mb = v => (v / 1e6).toFixed(1);
const seconds = (order.at(-1).at - order[0].at) / 1e6;
console.log(`${total} records, ${N} frames, ${(N / seconds).toFixed(1)} FPS while recording`);
console.log(`a frame: copies ${mb(mean(x => x.copied))} MB, mirror ${mb(mean(x => x.mirror))} MB, told of writes ${mb(mean(x => x.told))} MB, waits counted ${(mean(x => x.wait) / 1000).toFixed(1)} ms, dispatches ${mean(x => x.jobs.length).toFixed(0)}`);

// 1. Pages: how well do the simple guesses say what the next frame uses?
// An uncalled-for page wastes a move, a missed one stalls: both counted.
for (const [name, kind] of [['read', K.Read], ['rewritten by the CPU', K.CpuWrite], ['written by the card', K.CardWrite], ['possible reads', K.Possible]]) {
  const sets = order.map(x => x.sets[kind] ?? new Set());
  const score = guess => {
    let hit = 0, miss = 0, extra = 0;
    for (let i = 3; i < N; i++) {
      const g = guess(i), now = sets[i];
      let h = 0;
      for (const p of now) if (g.has(p)) h++;
      hit += h; miss += now.size - h; extra += g.size - h;
    }
    const each = v => (v / (N - 3)).toFixed(0);
    return `missed ${each(miss)}, uncalled for ${each(extra)} of ${each(hit + miss)} pages a frame`;
  };
  console.log(`pages ${name}:`);
  console.log(`  as last frame:          ${score(i => sets[i - 1])}`);
  console.log(`  as any of the last 3:   ${score(i => new Set([...sets[i - 1], ...sets[i - 2], ...sets[i - 3]]))}`);
  // A page by its own rhythm: the gap since its last use is the gap before that.
  const last = new Map(), gap = new Map();
  for (let i = 0; i < 3; i++) for (const p of sets[i]) { if (last.has(p)) gap.set(p, i - last.get(p)); last.set(p, i); }
  console.log(`  by each page's rhythm:  ${score(i => {
    for (const p of sets[i - 1]) { if (last.has(p) && last.get(p) !== i - 1) gap.set(p, i - 1 - last.get(p)); last.set(p, i - 1); }
    const g = new Set();
    for (const [p, at] of last) if ((gap.get(p) ?? 1) === i - at) g.add(p);
    return g;
  })}`);
  const used = new Map();
  sets.forEach(s => s.forEach(p => used.set(p, (used.get(p) ?? 0) + 1)));
  const share = k => [...used.values()].filter(v => v >= k * N).length / 16;
  console.log(`  MB used at all ${(used.size / 16).toFixed(0)}, in every second frame or more ${share(0.5).toFixed(0)}, in under one of 20 ${(used.size / 16 - share(0.05)).toFixed(0)}`);
}

// 2. The perfect future for moves: what could be gained if every move had
// been made ahead. The copies' time is the CPU's; the card only gains where
// it stood waiting, which a perfect plan takes to zero.
// 3. Jobs whose outcome must be the same as `back` frames ago: the same
// signature, no input written since by anything but such a job, no output
// anyone else wrote. Upper bounds: unordered writes by draws and clears are
// not seen, and a root view's constants only in their first 256 bytes.
const key = r => 'texture' in r ? [`t${r.texture}`] : Array.from({ length: Math.min(r.count, 4096) }, (_, i) => `p${r.page + i}`);
const signatures = order.map(x => { const m = new Map(); for (const j of x.jobs) m.set(j.sig, (m.get(j.sig) ?? 0) + 1); return m; });
const by = new Map();
const tally = (j, what) => {
  let e = by.get(j.id);
  if (!e) by.set(j.id, e = { runs: 0, same: 0, clean: 0, alternate: 0, fixed: 0 });
  e[what]++;
};
let runs = 0, same = 0, clean = 0, unnamed = 0, noOut = 0;
for (let i = 1; i < N; i++) {
  const x = order[i], back = signatures[i - 1], left = new Map(back);
  const marks = new Set();
  const writers = new Map();
  for (const t of x.dirty) marks.add(`t${t}`);
  for (const p of x.sets[K.CpuWrite] ?? []) marks.add(`p${p}`);
  for (const t of order[i - 1].dirty) marks.add(`t${t}`);
  const states = x.jobs.map(j => {
    const n = left.get(j.sig) ?? 0;
    if (!n && i > 1 && signatures[i - 2].has(j.sig)) tally(j, 'alternate');
    if (n) left.set(j.sig, n - 1);
    const outs = [...new Set(j.outs.flatMap(key))];
    for (const o of outs) writers.set(o, (writers.get(o) ?? 0) + 1);
    return { j, same: n > 0, ins: [...new Set(j.ins.flatMap(key))], outs, clean: n > 0 && !(j.flags & 3) && outs.length > 0 };
  });
  for (let again = true; again;) {
    again = false;
    for (const s of states) {
      if (s.clean && (s.ins.some(r => r === 't0' || (marks.has(r) && !(s.outs.includes(r) && false))) || s.outs.some(o => writers.get(o) > 1 || marks.has(o)))) { s.clean = false; again = true; }
      if (!s.clean && !s.told) { s.told = true; again = true; for (const o of s.outs) marks.add(o); }
    }
  }
  // The looser test: the same call and no texture it reads was made a target
  // or a copy's destination; what other dispatches wrote is not asked.
  for (const s of states) {
    if (s.same && !(s.j.flags & 3) && !s.ins.some(r => r === 't0' || (r[0] === 't' && (x.dirty.has(+r.slice(1)))))) tally(s.j, 'fixed');
  }
  for (const s of states) {
    runs++; tally(s.j, 'runs');
    if (s.j.flags & 2) unnamed++;
    if (!s.outs.length) noOut++;
    if (s.same) { same++; tally(s.j, 'same'); }
    if (s.clean) { clean++; tally(s.j, 'clean'); }
  }
}
const pc = (a, b) => `${(100 * a / Math.max(b, 1)).toFixed(1)}%`;
console.log(`dispatches ${runs}: asked the same as a frame before ${pc(same, runs)}; provably the same outcome at most ${pc(clean, runs)}; read what nothing names ${pc(unnamed, runs)}; no output known ${pc(noOut, runs)}`);

// The card's time of each pipeline, from the run's log.
const ms = new Map();
if (log) {
  for (const l of fs.readFileSync(log, 'utf8').split('\n')) {
    for (const m of l.matchAll(/pipeline +([0-9.]+) ms a frame in +([0-9.]+) bindings[^:]*: (.*)$/g)) { const e = ms.get(m[3].trim()) ?? [0, 0]; ms.set(m[3].trim(), [e[0] + +m[1], e[1] + 1]); }
  }
}
// (Only the 48 largest of a table are in the log: the mean where it was.)
if (ms.size) {
  const t = { all: 0, same: 0, clean: 0, fixed: 0, alternate: 0 };
  const card = [...by].map(([id, e]) => ({ name: names.get(id) ?? id.toString(16), e })).filter(x => ms.has(x.name)).map(x => ({ ...x, ms: ms.get(x.name)[0] / ms.get(x.name)[1] }));
  for (const { e, ms } of card) { t.all += ms; for (const k of ['same', 'clean', 'fixed', 'alternate']) t[k] += ms * e[k] / e.runs; }
  console.log(`card time of the compute pipelines the log names: ${t.all.toFixed(1)} ms a frame; of it asked the same ${t.same.toFixed(2)} ms, same as two frames ago only ${t.alternate.toFixed(2)}, no input texture redrawn (loose) ${t.fixed.toFixed(2)}, provable (strict) ${t.clean.toFixed(2)}`);
  for (const c of card.sort((a, b) => b.ms - a.ms).slice(0, 25)) console.log(`  card ${c.ms.toFixed(2)} ms, same ${pc(c.e.same, c.e.runs)}, loose ${pc(c.e.fixed, c.e.runs)}, strict ${pc(c.e.clean, c.e.runs)}  ${c.name.slice(0, 60)}`);
}
const rows = [...by].map(([id, e]) => ({ name: names.get(id) ?? id.toString(16), ...e })).sort((a, b) => b.clean - a.clean || b.same - a.same);
for (const r of rows.slice(0, 40)) console.log(`  ${(r.runs / N).toFixed(1).padStart(6)} a frame, same ${pc(r.same, r.runs).padStart(6)}, provable ${pc(r.clean, r.runs).padStart(6)}  ${r.name.slice(0, 90)}`);
