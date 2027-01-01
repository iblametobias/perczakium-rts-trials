// Tick times in milliseconds.

export class Profiler {
  tickTimes = [];

  latest() {
    return this.tickTimes.at(-1) ?? 0;
  }

  recordTick(ms) {
    this.tickTimes.push(ms);
  }

  getStats() {
    const t = this.tickTimes.slice().sort((a, b) => a - b);
    const n = t.length;
    if (n === 0) return { avg: 0, med: 0, p99: 0, max: 0 };
    return {
      avg: t.reduce((sum, x) => sum + x, 0) / n,
      med: t[Math.floor(n / 2)],
      p99: t[Math.floor((n * 99) / 100)],
      max: t[n - 1],
    };
  }
}

export function formatDuration(ms) {
  if (ms >= 1000) return `${(ms / 1000).toFixed(2)}s`;
  if (ms >= 1) return `${ms.toFixed(2)}ms`;
  if (ms >= 0.001) return `${(ms * 1000).toFixed(2)}µs`;
  return `${(ms * 1e6).toFixed(2)}ns`;
}

export const formatStats = (s) =>
  `Average: ${formatDuration(s.avg)}, Median: ${formatDuration(s.med)}, Worst 1%: ${formatDuration(s.p99)}`;
