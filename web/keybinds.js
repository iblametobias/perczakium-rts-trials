// Same one/two-chord state machine as src/keybinds.rs.
class KeyMatcher {
  constructor(bindings) {
    this.bindings = Object.entries(bindings).sort(([a],[b]) => a.localeCompare(b))
      .map(([action, sequence]) => [action, sequence.map(KeyMatcher.chord)]);
    this.pending = null;
  }
  static chord(keys) { return [...new Set(keys.map(k => k.toUpperCase()))].sort().join('+'); }
  eventChord(key, down, modifiers) {
    const candidates = this.bindings.flatMap(([,seq])=>seq).map(c=>c.split('+'))
      .filter(keys=>keys.includes(key) && keys.every(k=>k===key || down.has(k) || modifiers.includes(k))
        && modifiers.every(k=>keys.includes(k))
        && keys.filter(k=>['CTRL','SHIFT','ALT','META'].includes(k)).every(k=>modifiers.includes(k)));
    candidates.sort((a,b)=>b.length-a.length || KeyMatcher.chord(a).localeCompare(KeyMatcher.chord(b)));
    return candidates[0] ?? [key, ...modifiers];
  }
  press(keys) {
    const next = KeyMatcher.chord(keys);
    if (!next) return null;
    const first = this.pending;
    this.pending = null;
    if (first !== null) {
      const match = this.bindings.find(([, seq]) => seq.length === 2 && seq[0] === first && seq[1] === next);
      if (match) return match[0];
    }
    if (this.bindings.some(([, seq]) => seq.length === 2 && seq[0] === next)) this.pending = next;
    return this.bindings.find(([, seq]) => seq.length === 1 && seq[0] === next)?.[0] ?? null;
  }
  standalone(keys) {
    const chord = KeyMatcher.chord(keys);
    return this.bindings.find(([, seq]) => seq.length === 1 && seq[0] === chord)?.[0] ?? null;
  }
  reset() { this.pending = null; }
}

if (typeof module !== 'undefined') module.exports = { KeyMatcher };
