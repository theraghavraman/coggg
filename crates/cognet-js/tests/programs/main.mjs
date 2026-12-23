import def, { count, up, later as soon, default as again } from './part.mjs'; import * as all from './part.mjs'; import data from './data.json' with { type: 'json' };
console.log(def(2), count, (up(), count), all.count, soon, again === def, Object.keys(all).join(), data.list.length, typeof import.meta.url);
const m = await import('./part.mjs'); console.log(m === all, m.count); try { await import('./missing.mjs'); } catch (e) { console.log(e.name); }
