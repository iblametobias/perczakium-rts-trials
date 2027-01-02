const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const vm = require('node:vm');
const html = fs.readFileSync(require('node:path').join(__dirname, 'index.html'), 'utf8');
const code = html.slice(html.indexOf('  const taskNames = '), html.indexOf('  function updateUnitInfo()'));

function fixture() {
  const elements = new Map();
  const element = id => {
    if (!elements.has(id)) elements.set(id, { hidden: true, style: {}, querySelector() { return this.label ??= {}; } });
    return elements.get(id);
  };
  const buttons = [...html.matchAll(/<button id="([^"]+)" type="button" data-task="(\d+)"/g)]
    .map(([,id,task]) => Object.assign(element(id), {dataset:{task}}));
  const emptySlots = [...html.matchAll(/class="empty-task-slot"/g)].map(() => ({hidden:false}));
  const context = {
    document: {getElementById: element, querySelectorAll: selector => selector === '[data-task]' ? buttons : emptySlots},
    snapshot: { units: [], buildings: [], resources:[1000], towerStats:[18,80,1], ticksPerSecond:20, finished:false },
    activeTeam:0, buildingKind:null, taskBusy:false, scenarioBusy:false,
    selectedBuildingRows: () => context.rows,
    rows: []
  };
  vm.createContext(context);
  vm.runInContext(code, context);
  return {
    ctx: context, elements, element,
    update(rows) { context.rows = rows; context.snapshot.buildings = rows; context.updateBuildingInfo(); },
    visible() { return buttons.filter(b => !b.hidden).map(b => Number(b.dataset.task)); },
    emptyCount() { return emptySlots.filter(slot => !slot.hidden).length; }
  };
}
const row = (kind, offers, queue = [], construction = 0) =>
  ({team:0,x:0,y:0,kind,id:String(kind),hp:100,maxHp:200,queueCount:queue.length,timer:20,size:32,rally:null,construction,speedUpgrade:false,cannonUnlocked:false,queue,offers,cap:2});

test('HQ and producer reuse the same first task position; building stats remain visible', () => {
  const f = fixture();
  f.update([row(2, [[2,30]])]);
  assert.deepEqual(f.visible(), [2]);
  assert.equal(f.emptyCount(), 7);
  assert.equal(f.element('building-health').textContent, 'HP 100 / 200');
  assert.equal(f.element('building-hp-bar').style.width, '50%');
  assert.equal(f.element('make-worker').label.textContent, 'Worker · 30 M');
  assert.equal(f.element('cancel-task').hidden, true);
  f.update([row(1, [[0,20],[5,25],[6,55],[7,40],[3,180],[4,250]])]);
  assert.deepEqual(f.visible(), [0,5,6,7,3,4]);
  assert.equal(f.emptyCount(), 2);
  assert.equal(f.element('make-cannon').hidden, true);
  assert.equal(f.element('make-worker').hidden, true);
});

test('mixed selection uses union of available tasks, preserving cost and population checks', () => {
  const f = fixture();
  f.ctx.snapshot.resources[0] = 25;
  f.update([row(2, [[2,30]]), row(1, [[0,20],[3,180]], [6,7])]);
  assert.deepEqual(f.visible(), [0,2,3]);
  assert.equal(f.emptyCount(), 4);
  assert.equal(f.element('make-unit').disabled, true); // cap reached by queued units
  assert.equal(f.element('make-worker').disabled, true);
  assert.equal(f.element('speed-upgrade').disabled, true);
  assert.equal(f.element('cancel-task').hidden, false);
  assert.equal(f.element('building-health').textContent, 'HP 200 / 400');
});

test('tower and unfinished buildings have stats but no production tasks', () => {
  const f = fixture();
  f.update([row(3, [])]);
  assert.deepEqual(f.visible(), []);
  assert.equal(f.emptyCount(), 8);
  assert.equal(f.element('building-role').textContent, 'Attack: 18 dmg · 80 range · 1s');
  assert.equal(f.element('delete-building').hidden, false);
  f.update([row(1, [], [], 40)]);
  assert.deepEqual(f.visible(), []);
  assert.equal(f.emptyCount(), 8);
  assert.match(f.element('building-queue').textContent, /Construction: 40 work left/);
});

test('the full mixed task menu fills nine slots without extra empty boxes', () => {
  const f = fixture();
  f.update([row(2, [[2,30]]), row(1, [[0,20],[5,25],[6,55],[7,40],[3,180],[4,250]], [5])]);
  assert.deepEqual(f.visible(), [0,5,6,7,2,3,4]);
  assert.equal(f.emptyCount(), 0);
});

test('building palette contains three map-shaped icons and six empty positions, with no HQ shortcut', () => {
  assert.deepEqual([...html.matchAll(/data-building="(\d+)"/g)].map(m => Number(m[1])), [0,1,3]);
  assert.equal([...html.matchAll(/class="building-icon"/g)].length, 3);
  assert.equal([...html.matchAll(/aria-label="Empty building slot"/g)].length, 6);
  assert.equal(require('../keybinds.json').build_hq, undefined);
});

test('mixed-resource purchases require mold and ore independently', () => {
  const f=fixture();
  f.ctx.snapshot.resources[0]=1000;
  f.ctx.snapshot.ore=[9];
  f.update([row(1, [[7,40,3,10]])]);
  assert.equal(f.element('make-ranged').disabled,true);
  f.ctx.snapshot.ore[0]=10;
  f.update([row(1, [[7,40,3,10]])]);
  assert.equal(f.element('make-ranged').disabled,false);
  assert.match(f.element('make-ranged').label.textContent,/40 M \+ 10 O/);
});
